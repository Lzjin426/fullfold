//! 搜索第四版（Search v4）内容高度/宽度/分栏判定、预览淡入与真实详情预览区。
//!
//! - 不硬编码 `520px` 分栏高度：按 `search4.html` `resizePanel()` 规则（图 568 / 非图 365
//!   下限减去顶栏高度，上限 `body_max_h`）随实际可见内容连续过渡（展开 285ms / 收起 180ms）。
//! - `search_split_visible` 为宽度、分栏、行点击与 `Esc` 退出的唯一真相源：
//!   无结果、未展开或窄视口下不占分栏宽、不吞 `Esc`。
//! - 预览区仅展示真实字段（视频封面/时长/平台/就绪态、所属文件夹、正文高亮/批注原文、
//!   同 `source_url` 关联剪藏）；缺失字段/核心未支持的索引类型不造假数据。

use super::grid::{image_grid_tile_size, single_line_text, GRID_COLS, GRID_GAP, GRID_PAD_BOTTOM, GRID_PAD_TOP};
use super::render::split_snippet;
use super::sources::item_source_marker;
use super::v3::{
    SearchPanelV3State, SEARCH_COLLAPSE_MS, SEARCH_EXPAND_MS, SEARCH_PREVIEW_FADE_MS,
    SEARCH_PREVIEW_SHIFT_PX, SPLIT_MIN_VIEWPORT_W,
};
use super::*;
use crate::api::{Item, ItemId};
use crate::motion::{Curve, Tween};
use gpui_kit::prelude::FluentBuilder;

/// 双栏预览是否真实可见（宽度计算、布局、行点击与 `Esc` 共享唯一判定）。
pub fn search_split_visible(
    expanded: bool,
    preview_open: bool,
    total_visible: usize,
    viewport_w: f32,
) -> bool {
    expanded && preview_open && total_visible > 0 && viewport_w >= SPLIT_MIN_VIEWPORT_W
}

/// 少量/单组结果判定（对齐 `search4.html` `#win.few`）。
pub fn search_panel_is_few(
    multi_mode: bool,
    scope: PanelScope,
    total_visible: usize,
    show_recents: bool,
    distinct_groups: usize,
) -> bool {
    !multi_mode
        && scope == PanelScope::All
        && (total_visible < 3 || show_recents || distinct_groups <= 1)
}

/// 是否渲染整行来源筛选条（少量结果隐藏整行来源；已激活非全部筛选或外部查询在途时保留）。
pub fn search_show_source_bar(
    is_few: bool,
    source_filter: PanelSourceFilter,
    external_pending: bool,
) -> bool {
    !is_few || source_filter != PanelSourceFilter::All || external_pending
}

/// 估算列表区自然内容高度（px），用于动态内容高度连续过渡，避免固定 `520px` 死白。
pub fn estimate_search_list_height(
    image_count: usize,
    clip_row_count: usize,
    body_row_count: usize,
    show_headers: bool,
    left_pane_w: f32,
) -> f32 {
    let mut h = super::frame::SEARCH_RESULT_LIST_PAD_TOP + super::frame::SEARCH_RESULT_LIST_PAD_BOTTOM;
    if image_count > 0 {
        if show_headers {
            h += super::frame::SEARCH_RESULT_GROUP_HEADER_FIRST_H;
        }
        let rows = image_count.div_ceil(GRID_COLS);
        let (_, tile_h) = image_grid_tile_size((left_pane_w - super::frame::SEARCH_RESULT_LIST_PAD_X * 2.0).max(180.0));
        h += GRID_PAD_TOP + rows as f32 * tile_h + rows.saturating_sub(1) as f32 * GRID_GAP + GRID_PAD_BOTTOM;
    }
    let text_rows = clip_row_count + body_row_count;
    if text_rows > 0 {
        if show_headers {
            h += super::frame::SEARCH_RESULT_GROUP_HEADER_H;
        }
        h += text_rows as f32 * super::frame::SEARCH_RESULT_ROW_H;
    }
    h
}

/// 同步托盘目标高度补间（展开/增高 285ms，收起 180ms；打断平滑；减弱动效瞬时落位）。
pub fn sync_search_panel_height(
    v3: &mut SearchPanelV3State,
    target_h: f32,
    expanded: bool,
    reduce_motion: bool,
    now: Instant,
) {
    let target = if expanded { target_h.max(0.0) } else { 0.0 };
    if reduce_motion {
        v3.height_anim.jump(target);
        return;
    }
    let cur = v3.height_anim.value(now);
    if (cur - target).abs() <= 0.5 && v3.height_anim.done(now) {
        return;
    }
    let (dur, curve) = if expanded {
        (SEARCH_EXPAND_MS, Curve::EaseOut)
    } else {
        (SEARCH_COLLAPSE_MS, Curve::EaseIn)
    };
    v3.height_anim.retarget(target, dur, curve, now);
}

/// 双栏切换选中条目时触发第四版 `peekIn` 淡入（230ms ease，从 -6px 滑入；减弱动效直接 1.0）。
pub fn sync_search_preview_fade(
    v3: &mut SearchPanelV3State,
    key: &str,
    reduce_motion: bool,
    now: Instant,
) -> f32 {
    if v3.preview_fade_key.as_deref() != Some(key) {
        v3.preview_fade_key = Some(key.to_string());
        if reduce_motion {
            v3.preview_fade.jump(1.0);
        } else {
            let mut tw = Tween::new(0.0);
            tw.retarget(1.0, SEARCH_PREVIEW_FADE_MS, Curve::CssEase, now);
            v3.preview_fade = tw;
        }
    } else if reduce_motion && !v3.preview_fade.done(now) {
        v3.preview_fade.jump(1.0);
    }
    v3.preview_fade.value(now).clamp(0.0, 1.0)
}

/// 预览层帧映射：进度 → (不透明度, 水平偏移 px)；起点 -6px，落位 0。
pub fn search_preview_fade_frame(progress: f32) -> (f32, f32) {
    let p = progress.clamp(0.0, 1.0);
    (p, -SEARCH_PREVIEW_SHIFT_PX * (1.0 - p))
}

/// 预览分栏关闭（按钮切换/Esc/零结果/收起）时清掉淡入 key，下次重新打开重新播放 `peekIn`。
pub fn reset_search_preview_fade_if_hidden(v3: &mut SearchPanelV3State, split_active: bool) {
    if !split_active {
        v3.preview_fade_key = None;
    }
}

pub fn format_video_duration(ms: u64) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

impl AppView {
    fn related_clips_for_image(&self, item: &ItemSummary) -> Vec<(ItemId, String, Option<String>)> {
        let Some(url) = item.source_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut push_if = |cand: &ItemSummary| {
            if cand.id != item.id
                && cand.kind == ItemKind::Article
                && cand.source_url.as_deref().map(str::trim) == Some(url)
                && !out.iter().any(|(id, _, _)| id == &cand.id)
            {
                out.push((cand.id.clone(), cand.title.clone(), cand.author.clone()));
            }
        };
        if let Some(panel) = &self.navigation.search_panel {
            for cand in &panel.internal_title_hits {
                push_if(cand);
            }
        }
        for cand in self.collection.items.iter() {
            push_if(cand);
        }
        out.truncate(4);
        out
    }

    pub(super) fn render_preview_folders(&self, detail: &Item, cx: &mut Context<Self>) -> Option<Div> {
        if detail.folders.is_empty() {
            return None;
        }
        let p = self.palette;
        let mut row = h_flex().gap(px(6.)).items_center().flex_wrap();
        let mut any = false;
        for fid in &detail.folders {
            let Some(f) = self.collection.folders.iter().find(|f| &f.id == fid) else {
                continue;
            };
            any = true;
            let fid_c = f.id.clone();
            let label = f.name.clone();
            row = row.child(
                h_flex()
                    .id(SharedString::from(format!("sp:v3:fld:{}", f.id)))
                    .h(px(22.))
                    .px(px(7.))
                    .gap(px(4.))
                    .rounded(px(5.))
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.divider)
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(p.text_secondary)
                    .hover(|h| h.bg(p.hover).text_color(p.text))
                    .child(icon_el(IconName::Folder, 11.5, p.text_tertiary))
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.close_search_panel(window, cx);
                        this.set_nav(NavSel::Folder(fid_c.clone()), window, cx);
                        cx.notify();
                    })),
            );
        }
        any.then_some(row)
    }

    fn render_preview_highlights(&self, detail: &Item) -> Option<Div> {
        if detail.highlights.is_empty() {
            return None;
        }
        let p = self.palette;
        let mut col = v_flex().gap(px(6.)).pt(px(2.));
        let mut shown = 0usize;
        for hl in detail.highlights.iter().take(3) {
            let quote = hl.quote.trim();
            let note = hl.note.trim();
            if quote.is_empty() && note.is_empty() {
                continue;
            }
            shown += 1;
            let mut card = v_flex()
                .w_full()
                .pl(px(9.))
                .py(px(4.))
                .gap(px(2.))
                .border_l_2()
                .border_color(p.accent);
            if !quote.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.5))
                        .text_color(p.text_secondary)
                        .child(quote.to_string()),
                );
            }
            if !note.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(11.))
                        .line_height(relative(1.45))
                        .text_color(p.text_tertiary)
                        .child(format!("{}：{}", crate::i18n::t("批注"), note)),
                );
            }
            col = col.child(card);
        }
        (shown > 0).then_some(col)
    }

    pub(super) fn render_search_v3_preview(
        &mut self,
        selected: usize,
        base_style: &TextStyle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let now = Instant::now();
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let hit = self.navigation.search_panel.as_ref().and_then(|panel| match panel.hit_at(selected) {
            Some(PanelHit::Title(item)) => Some(Ok(item.clone())),
            Some(PanelHit::Body(body)) => Some(Err(body.clone())),
            None => None,
        });
        let pane = v_flex()
            .id("sp:v3:peek")
            .w_full()
            .h_full()
            .overflow_y_scrollbar()
            .p(px(19.))
            .gap(px(10.))
            .bg(p.subtle)
            .border_l_1()
            .border_color(p.divider);
        let Some(hit) = hit else {
            return pane
                .items_center()
                .justify_center()
                .child(div().text_size(px(12.5)).text_color(p.text_tertiary).child(crate::i18n::t("选择结果预览")))
                .into_any_element();
        };
        let fade_key = match &hit {
            Ok(item) => format!("t:{}", item.id),
            Err(body) => format!("b:{}", body.id),
        };
        let fade = self
            .navigation
            .search_panel
            .as_mut()
            .map(|panel| sync_search_preview_fade(&mut panel.v3, &fade_key, reduce_motion, now))
            .unwrap_or(1.0);
        let (fade_alpha, fade_shift) = search_preview_fade_frame(fade);
        let mut inner = v_flex().w_full().gap(px(10.)).opacity(fade_alpha);
        if fade_shift.abs() > 0.05 {
            inner = inner.ml(px(fade_shift));
        }
        match hit {
            Ok(item) => {
                let detail = if item.origin.is_none() {
                    self.preview_detail_for(&item.id)
                } else {
                    None
                };
                if item.kind == ItemKind::Image {
                    let thumb = if item.origin.is_some() {
                        self.external_thumb_for(&item, 1024).or_else(|| self.external_thumb_for(&item, 512))
                    } else {
                        self.thumb_for(&item.id, 1024).or_else(|| self.thumb_for(&item.id, 512))
                    };
                    let r_inner = inner_border_radius(11.0, 1.0);
                    if let Some(path) = thumb {
                        inner = inner.child(
                            div()
                                .id("sp:v3:hero")
                                .w_full().h(px(210.)).rounded(px(11.)).bg(p.canvas)
                                .border_1().border_color(p.divider).overflow_hidden().cursor_pointer()
                                .child(crate::ui::widgets::asset_img(path.as_path()).size_full().object_fit(ObjectFit::Contain).rounded(px(r_inner)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.panel_open_hit(selected, window, cx);
                                })),
                        );
                    }
                } else if item.kind == ItemKind::Video {
                    let poster = self.thumb_for(&item.id, 1024).or_else(|| self.thumb_for(&item.id, 512));
                    let r_inner = inner_border_radius(10.0, 1.0);
                    let mut box_el = div()
                        .id("sp:v3:video-hero")
                        .relative()
                        .w_full().h(px(180.)).rounded(px(10.)).bg(p.canvas)
                        .border_1().border_color(p.divider).overflow_hidden().cursor_pointer()
                        .flex().items_center().justify_center()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.panel_open_hit(selected, window, cx);
                        }));
                    if let Some(path) = poster {
                        box_el = box_el.child(
                            crate::ui::widgets::asset_img(path.as_path())
                                .absolute().inset_0().size_full().object_fit(ObjectFit::Cover).rounded(px(r_inner)),
                        );
                    }
                    box_el = box_el.child(
                        div()
                            .w(px(38.)).h(px(38.)).rounded(px(19.))
                            .bg(crate::palette::with_alpha(0x141416, 0.72))
                            .border_1().border_color(hsla(0., 0., 1., 0.24))
                            .flex().items_center().justify_center()
                            .child(icon_el(IconName::Play, 16., hsla(0., 0., 0.98, 0.96))),
                    );
                    inner = inner.child(box_el);
                } else {
                    inner = inner.child(
                        div().w(px(36.)).h(px(36.)).rounded(px(9.)).bg(p.canvas).border_1().border_color(p.divider)
                            .flex().items_center().justify_center()
                            .child(icon_el(IconName::BookOpen, 18., p.text_secondary)),
                    );
                }
                inner = inner.child(
                    div().text_size(px(15.5)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.4)).text_color(p.text).child(item.title.clone()),
                );
                let marker = item_source_marker(&item);
                let mut meta = vec![marker.clone()];
                if let Some(origin) = item.origin.as_ref() {
                    let repo = origin.repo_name.trim();
                    if !repo.is_empty() && !repo.eq_ignore_ascii_case(&marker) {
                        meta.push(repo.to_string());
                    }
                } else if item.kind != ItemKind::Image
                    && let Some(site) = crate::site_name(item.source_url.as_deref())
                    && !site.trim().is_empty()
                {
                    meta.push(site);
                }
                if let Some(author) = item.author.as_deref().filter(|s| !s.trim().is_empty()) {
                    meta.push(author.trim().to_string());
                }
                if item.kind == ItemKind::Video {
                    if let Some(plat) = item.platform.as_deref().filter(|s| !s.trim().is_empty()) {
                        meta.push(plat.trim().to_string());
                    }
                    if item.duration_ms > 0 {
                        meta.push(format_video_duration(item.duration_ms));
                    }
                    meta.push(if item.video_ready {
                        crate::i18n::t("已下载可离线播放").to_string()
                    } else {
                        crate::i18n::t("仅登记链接").to_string()
                    });
                } else if !item.ext.is_empty() {
                    meta.push(item.ext.to_uppercase());
                }
                if item.kind == ItemKind::Image && item.width > 0 && item.height > 0 {
                    meta.push(format!("{} × {}", item.width, item.height));
                }
                if item.added_at > 0 {
                    meta.push(crate::fake::fmt_date_cn(item.added_at));
                }
                inner = inner.child(div().text_size(px(11.5)).text_color(p.text_tertiary).child(meta.join(" · ")));
                if !item.tags.is_empty() {
                    let mut tags = h_flex().gap(px(5.)).flex_wrap();
                    for tag in item.tags.iter().take(8) {
                        tags = tags.child(
                            div().px(px(6.)).py(px(1.5)).rounded(px(5.)).bg(p.canvas).border_1().border_color(p.divider)
                                .text_size(px(11.)).text_color(p.text_secondary).child(format!("# {tag}")),
                        );
                    }
                    inner = inner.child(tags);
                }
                if let Some(excerpt) = item.excerpt.as_deref().filter(|s| !s.trim().is_empty()) {
                    inner = inner.child(div().text_size(px(12.5)).line_height(relative(1.6)).text_color(p.text_secondary).child(excerpt.trim().to_string()));
                }
                if let Some(ref d) = detail {
                    if let Some(hls) = self.render_preview_highlights(d) {
                        inner = inner.child(
                            v_flex().gap(px(4.))
                                .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(p.text_tertiary).child(crate::i18n::t("原文摘录")))
                                .child(hls),
                        );
                    }
                    if let Some(row) = self.render_preview_rating_and_folders(&item, d, cx) {
                        inner = inner.child(row);
                    }
                }
                if item.kind == ItemKind::Image {
                    let has_real_sources = detail.as_ref().is_some_and(|d| !d.sources.is_empty());
                    if let Some(src) = detail.as_ref().and_then(|d| self.render_preview_sources(d, cx)) {
                        inner = inner.child(src);
                    }
                    let related = if has_real_sources { Vec::new() } else { self.related_clips_for_image(&item) };
                    if !related.is_empty() {
                        let mut rel_col = v_flex().w_full().pt(px(4.)).gap(px(4.)).border_t_1().border_color(p.divider).child(
                            div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(p.text_tertiary)
                                .child(format!("{} · {}", crate::i18n::t("关联剪藏"), related.len())),
                        );
                        for (rid, rtitle, rauthor) in related {
                            let rid_c = rid.clone();
                            rel_col = rel_col.child(
                                h_flex()
                                    .id(SharedString::from(format!("sp:v3:rel:{rid}")))
                                    .w_full().px(px(8.)).py(px(6.)).gap(px(6.)).rounded(px(7.)).bg(p.canvas)
                                    .border_1().border_color(p.divider).items_center().cursor_pointer()
                                    .hover(|h| h.bg(p.hover))
                                    .child(icon_el(IconName::BookOpen, 12.5, p.text_tertiary))
                                    .child(
                                        v_flex().flex_1().min_w(px(0.))
                                            .child(div().text_size(px(12.)).text_color(p.text).whitespace_nowrap().overflow_hidden().text_ellipsis().child(single_line_text(&rtitle).into_owned()))
                                            .when_some(rauthor.filter(|a| !a.trim().is_empty()), |d, a| {
                                                d.child(div().text_size(px(10.5)).text_color(p.text_tertiary).whitespace_nowrap().overflow_hidden().text_ellipsis().child(single_line_text(&a).into_owned()))
                                            }),
                                    )
                                    .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.close_search_panel(window, cx);
                                        this.clear_filters_for_hit_jump();
                                        this.navigation.pending_panel_open = Some(rid_c.clone());
                                        this.set_space(AppSpace::Clips, window, cx);
                                        cx.notify();
                                    })),
                            );
                        }
                        inner = inner.child(rel_col);
                    }
                }
                let (open_icon, open_label) = match item.kind {
                    ItemKind::Image => (IconName::Expand, crate::i18n::t("查看原图")),
                    ItemKind::Video => (IconName::Video, crate::i18n::t("播放视频")),
                    ItemKind::Article => (IconName::BookOpen, crate::i18n::t("打开文章")),
                };
                inner = inner.child(
                    h_flex().pt(px(4.)).child(
                        h_flex()
                            .id("sp:v3:open")
                            .h(px(30.)).px(px(12.)).gap(px(6.)).rounded(px(7.)).bg(p.text).cursor_pointer()
                            .items_center().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(p.canvas)
                            .hover(|h| h.opacity(0.88))
                            .child(icon_el(open_icon, 13., p.canvas))
                            .child(open_label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.panel_open_hit(selected, window, cx);
                            })),
                    ),
                );
                if item.origin.is_some() {
                    inner = inner.child(
                        div().text_size(px(11.5)).text_color(p.text_tertiary)
                            .child(crate::i18n::t("外部图片只读，标签仅保存在 Fullfold 中。")),
                    );
                }
            }
            Err(body) => {
                let detail = self.preview_detail_for(&body.id);
                let (raw_snippet, spans) = split_snippet(&body.snippet);
                let mut st = TextStyle { color: p.text_secondary, ..base_style.clone() };
                st.font_size = px(12.5).into();
                let hi = spans.into_iter().map(|(b, e)| {
                    (b..e, HighlightStyle { color: Some(p.accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })
                });
                let snippet_el = StyledText::new(raw_snippet).with_default_highlights(&st, hi);
                inner = inner
                    .child(div().text_size(px(11.5)).text_color(p.text_tertiary).child(crate::i18n::t("正文命中")))
                    .child(div().text_size(px(15.5)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.4)).text_color(p.text).child(body.title))
                    .child(div().text_size(px(12.5)).line_height(relative(1.65)).child(snippet_el));
                if let Some(ref d) = detail {
                    if let Some(hls) = self.render_preview_highlights(d) {
                        inner = inner.child(
                            v_flex().gap(px(4.))
                                .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(p.text_tertiary).child(crate::i18n::t("原文摘录")))
                                .child(hls),
                        );
                    }
                    if let Some(flds) = self.render_preview_folders(d, cx) {
                        inner = inner.child(flds);
                    }
                }
                inner = inner.child(
                    h_flex().pt(px(4.)).child(
                        h_flex()
                            .id("sp:v3:open-body")
                            .h(px(30.)).px(px(12.)).gap(px(6.)).rounded(px(7.)).bg(p.text).cursor_pointer()
                            .items_center().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(p.canvas)
                            .hover(|h| h.opacity(0.88))
                            .child(icon_el(IconName::BookOpen, 13., p.canvas))
                            .child(crate::i18n::t("定位到正文"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.panel_open_hit(selected, window, cx);
                            })),
                    ),
                );
            }
        }
        pane.child(inner).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::search_panel::v3::{sync_search_panel_width, SEARCH_WIDTH_MS};

    #[::core::prelude::v1::test]
    fn split_visible_guards_empty_collapsed_and_narrow() {
        assert!(!search_split_visible(false, true, 5, 1280.0));
        assert!(!search_split_visible(true, false, 5, 1280.0));
        assert!(!search_split_visible(true, true, 0, 1280.0));
        assert!(!search_split_visible(true, true, 5, 800.0));
        assert!(search_split_visible(true, true, 1, 860.0));
    }

    #[::core::prelude::v1::test]
    fn filtered_empty_state_and_result_rows_use_actual_content_height() {
        let empty_h = super::frame::search_body_content_h(
            false, PanelViewState::NoResults, true, 0.0,
        );
        assert_eq!(empty_h, super::frame::SEARCH_FILTERED_EMPTY_BODY_H);
        assert!(empty_h >= 110.0, "filtered empty state must not be clipped to 60px: {empty_h}");
        assert_eq!(
            super::frame::search_body_content_h(false, PanelViewState::Results, false, 321.0),
            321.0
        );
        // 两行文本结果行真实高度 62px（42px 内容 + 上下各 10px）；分组标题首组 29 / 其余 35。
        assert_eq!(super::frame::SEARCH_RESULT_ROW_H, 62.0);
        assert_eq!(super::frame::SEARCH_RESULT_GROUP_HEADER_H, 35.0);
        let list_pad = super::frame::SEARCH_RESULT_LIST_PAD_TOP + super::frame::SEARCH_RESULT_LIST_PAD_BOTTOM;
        let clips = estimate_search_list_height(0, 2, 0, false, 948.0);
        let bodies = estimate_search_list_height(0, 0, 2, false, 948.0);
        assert_eq!(clips, bodies);
        assert_eq!(clips, list_pad + 2.0 * 62.0);
        let headers = estimate_search_list_height(0, 2, 0, true, 948.0);
        assert_eq!(headers, list_pad + 35.0 + 2.0 * 62.0);
    }

    #[::core::prelude::v1::test]
    fn few_results_hide_source_bar_unless_filtered_or_pending() {
        assert!(search_panel_is_few(false, PanelScope::All, 2, false, 2));
        assert!(search_panel_is_few(false, PanelScope::All, 8, false, 1));
        assert!(!search_panel_is_few(false, PanelScope::All, 5, false, 2));
        assert!(!search_panel_is_few(true, PanelScope::All, 1, false, 1));
        assert!(!search_show_source_bar(true, PanelSourceFilter::All, false));
        assert!(search_show_source_bar(true, PanelSourceFilter::Local, false));
        assert!(search_show_source_bar(true, PanelSourceFilter::All, true));
        assert!(search_show_source_bar(false, PanelSourceFilter::All, false));
    }

    #[::core::prelude::v1::test]
    fn height_width_and_preview_fade_timings_interrupt_and_reduce_motion() {
        assert_eq!(SEARCH_EXPAND_MS, 285.0);
        assert_eq!(SEARCH_COLLAPSE_MS, 180.0);
        assert_eq!(SEARCH_WIDTH_MS, 270.0);
        let t0 = Instant::now();
        let mut v3 = SearchPanelV3State::new(1280.0);
        sync_search_panel_height(&mut v3, 300.0, true, false, t0);
        let t_mid = t0 + Duration::from_millis(120);
        let mid_h = v3.height_anim.value(t_mid);
        assert!(mid_h > 0.0 && mid_h < 300.0);
        // 中途打断收起：新起点连续不跳。
        sync_search_panel_height(&mut v3, 0.0, false, false, t_mid);
        assert!((v3.height_anim.value(t_mid) - mid_h).abs() < 1e-3);
        assert_eq!(v3.height_anim.value(t_mid + Duration::from_millis(200)), 0.0);
        // 宽 270ms 打断连续；双栏定稿宽度 948。
        sync_search_panel_width(&mut v3, 948.0, false, t0);
        let mid_w = v3.width_anim.value(t_mid);
        assert!(mid_w > 626.0 && mid_w < 948.0);
        sync_search_panel_width(&mut v3, 626.0, false, t_mid);
        assert!((v3.width_anim.value(t_mid) - mid_w).abs() < 1e-3);
        assert_eq!(v3.width_anim.value(t_mid + Duration::from_millis(280)), 626.0);
        // 减弱动效瞬时落位。
        sync_search_panel_height(&mut v3, 400.0, true, true, t_mid);
        assert_eq!(v3.height_anim.value(t_mid), 400.0);
        // 预览切换淡入：第四版 peekIn 230ms ease，起点 -6px，落位 0。
        let a0 = sync_search_preview_fade(&mut v3, "t:1", false, t0);
        assert!(a0 < 0.05);
        assert_eq!(search_preview_fade_frame(a0), (a0, -6.0));
        let mid_a = sync_search_preview_fade(&mut v3, "t:1", false, t0 + Duration::from_millis(160));
        assert!(mid_a > 0.5 && mid_a < 0.99, "160ms 应仍在 230ms 过渡中: {mid_a}");
        let end_a = sync_search_preview_fade(&mut v3, "t:1", false, t0 + Duration::from_millis(230));
        assert!(end_a >= 0.999, "230ms 应落位: {end_a}");
        assert_eq!(search_preview_fade_frame(end_a), (1.0, 0.0));
        assert_eq!(sync_search_preview_fade(&mut v3, "t:2", true, t0), 1.0);
        // 关闭预览分栏后清 key，再次打开同一结果会重新播放淡入。
        reset_search_preview_fade_if_hidden(&mut v3, false);
        assert!(v3.preview_fade_key.is_none());
        reset_search_preview_fade_if_hidden(&mut v3, true);
        let replay = sync_search_preview_fade(&mut v3, "t:1", false, t0);
        assert!(replay < 0.05);
        assert_eq!(format_video_duration(125_000), "2:05");
        assert_eq!(format_video_duration(3_723_000), "1:02:03");
    }
}
