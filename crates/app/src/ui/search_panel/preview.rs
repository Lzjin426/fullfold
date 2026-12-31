//! 搜索第四版（Search v4）内容高度/宽度/分栏判定、预览淡入与真实详情预览区。
//!
//! - 不硬编码 `520px` 分栏高度：按 `search4.html` `resizePanel()` 规则（图 568 / 非图 365
//!   下限减去顶栏高度，上限 `body_max_h`）随实际可见内容连续过渡（展开 285ms / 收起 180ms）。
//! - `search_split_visible` 为宽度、分栏、行点击与 `Esc` 退出的唯一真相源：
//!   无结果、未展开或窄视口下不占分栏宽、不吞 `Esc`。
//! - 预览区仅展示真实字段（视频封面/时长/平台/就绪态、所属文件夹、正文高亮/批注原文、
//!   同 `source_url` 关联剪藏）；缺失字段/核心未支持的索引类型不造假数据。

use super::grid::single_line_text;
use super::render::split_snippet;
use super::sources::item_source_marker;
use super::*;
use crate::api::{AnnotationHit, FolderHit, Item, ItemId};
use gpui_kit::prelude::FluentBuilder;

pub use super::preview_model::{
    estimate_search_list_height, format_video_duration, reset_search_preview_fade_if_hidden,
    search_panel_is_few, search_preview_fade_frame, search_preview_toggle_visible,
    search_show_source_bar, search_split_visible, sync_search_panel_height,
    sync_search_preview_fade,
};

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
        pane_w: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let now = Instant::now();
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let hit = self.navigation.search_panel.as_ref().and_then(|panel| match panel.hit_at(selected) {
            Some(PanelHit::Title(item)) => Some(PreviewHit::Title(item.clone())),
            Some(PanelHit::Body(body)) => Some(PreviewHit::Body(body.clone())),
            Some(PanelHit::Annotation(annotation)) => Some(PreviewHit::Annotation(annotation.clone())),
            Some(PanelHit::Folder(folder)) => Some(PreviewHit::Folder(folder.clone())),
            None => None,
        });
        let pane = v_flex()
            .id("sp:v3:peek")
            .w_full()
            .h_full()
            .overflow_y_scrollbar()
            .px(px(20.))
            .pt(px(19.))
            .pb(px(14.))
            .gap(px(10.))
            .bg(p.subtle)
            .border_l_1()
            .border_color(p.divider);
        let Some(hit) = hit else {
            return pane
                .items_center()
                .justify_center()
                .child(
                    crate::ui::empty_state::empty_compact_hint(
                        crate::i18n::t("选择结果预览").to_string(),
                        p.text_tertiary,
                    )
                    .text_center(),
                )
                .into_any_element();
        };
        let fade_key = match &hit {
            PreviewHit::Title(item) => format!("t:{}", item.id),
            PreviewHit::Body(body) => format!("b:{}", body.id),
            PreviewHit::Annotation(annotation) => {
                format!("a:{}:{}", annotation.item_id, annotation.highlight_id)
            }
            PreviewHit::Folder(folder) => format!("f:{}", folder.id),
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
            PreviewHit::Title(item) => {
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
                        // 第四版精修稿：hero 自适应 `max-height: min(30vh, 250px)`，按真实宽高比算显示框。
                        let max_h = (self.viewport_h * 0.30).min(250.0);
                        let avail_w = (pane_w - 41.0).max(120.0);
                        let (img_w, img_h) = if item.width > 0 && item.height > 0 {
                            let natural_h = avail_w * item.height as f32 / item.width as f32;
                            let h = natural_h.min(max_h);
                            let w = (h * item.width as f32 / item.height as f32).min(avail_w);
                            (w, h)
                        } else {
                            (avail_w, max_h.min(210.0))
                        };
                        inner = inner.child(
                            div()
                                .id("sp:v3:hero")
                                .w_full().rounded(px(11.)).bg(p.subtle)
                                .flex().items_center().justify_center().overflow_hidden().cursor_pointer()
                                .child(
                                    crate::ui::widgets::asset_img(path.as_path())
                                        .w(px(img_w)).h(px(img_h))
                                        .object_fit(ObjectFit::Cover)
                                        .rounded(px(r_inner)),
                                )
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
                } else if item.kind == ItemKind::Article {
                    let thumb = self.thumb_for(&item.id, 1024).or_else(|| self.thumb_for(&item.id, 512));
                    if let Some(path) = thumb {
                        let max_h = (self.viewport_h * 0.30).min(250.0);
                        let avail_w = (pane_w - 41.0).max(120.0);
                        let img_h = (avail_w * 0.62).min(max_h).max(120.0);
                        inner = inner.child(
                            div()
                                .id("sp:v3:article-hero")
                                .w_full().rounded(px(11.)).bg(p.subtle)
                                .flex().items_center().justify_center().overflow_hidden().cursor_pointer()
                                .child(
                                    crate::ui::widgets::asset_img(path.as_path())
                                        .w(px(avail_w)).h(px(img_h))
                                        .object_fit(ObjectFit::Cover)
                                        .rounded(px(inner_border_radius(11.0, 1.0))),
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.panel_open_hit(selected, window, cx);
                                })),
                        );
                    } else {
                        inner = inner.child(
                            div().w(px(36.)).h(px(36.)).rounded(px(9.)).bg(p.canvas).border_1().border_color(p.divider)
                                .flex().items_center().justify_center()
                                .child(icon_el(IconName::BookOpen, 18., p.text_secondary)),
                        );
                    }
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
                inner = inner.child(div().text_size(px(12.)).text_color(p.text_tertiary).child(meta.join(" · ")));
                if !item.tags.is_empty() {
                    let mut tags = h_flex().gap(px(6.)).flex_wrap();
                    for tag in item.tags.iter().take(8) {
                        tags = tags.child(
                            div().px(px(7.)).py(px(2.)).rounded(px(5.)).bg(p.active)
                                .text_size(px(11.5)).text_color(p.text_secondary).child(format!("#{tag}")),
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
                                        if let Some(ix) =
                                            this.locate_clip_target_or_query(&rid_c, window, cx)
                                        {
                                            this.collection.selection = vec![rid_c.clone()];
                                            this.collection.anchor_ix = Some(ix);
                                            this.load_selection();
                                            this.open_any(ix, window, cx);
                                        }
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
            PreviewHit::Body(body) => {
                let detail = self.preview_detail_for(&body.id);
                let (raw_snippet, spans) = split_snippet(&body.snippet);
                let mut st = TextStyle { color: p.text_secondary, ..base_style.clone() };
                st.font_size = px(12.5).into();
                let hi = spans.into_iter().map(|(b, e)| {
                    (b..e, HighlightStyle { color: Some(p.accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })
                });
                let snippet_el = StyledText::new(raw_snippet).with_default_highlights(&st, hi);
                let body_thumb = self.thumb_for(&body.id, 1024).or_else(|| self.thumb_for(&body.id, 512));
                inner = inner
                    .child(div().text_size(px(11.5)).text_color(p.text_tertiary).child(crate::i18n::t("正文命中")));
                if let Some(path) = body_thumb {
                    inner = inner.child(
                        div()
                            .id("sp:v3:body-hero")
                            .w_full().h(px(150.)).rounded(px(10.)).bg(p.subtle)
                            .overflow_hidden().cursor_pointer()
                            .child(
                                crate::ui::widgets::asset_img(path.as_path())
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .rounded(px(inner_border_radius(10.0, 1.0))),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.panel_open_hit(selected, window, cx);
                            })),
                    );
                }
                inner = inner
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
            PreviewHit::Annotation(hit) => {
                inner = inner.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("批注")),
                );
                inner = inner.child(
                    h_flex()
                        .items_center()
                        .gap(px(7.))
                        .child(
                            div()
                                .w(px(34.))
                                .h(px(34.))
                                .rounded(px(9.))
                                .bg(p.canvas)
                                .border_1()
                                .border_color(p.divider)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::Highlighter, 17., p.text_secondary)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(15.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .line_height(relative(1.4))
                                .text_color(p.text)
                                .child(single_line_text(&hit.item_title).into_owned()),
                        ),
                );
                if !hit.quote.trim().is_empty() {
                    inner = inner.child(
                        v_flex()
                            .w_full()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_tertiary)
                                    .child(crate::i18n::t("原文摘录")),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .pl(px(9.))
                                    .py(px(5.))
                                    .border_l_2()
                                    .border_color(p.accent)
                                    .text_size(px(12.5))
                                    .line_height(relative(1.6))
                                    .text_color(p.text_secondary)
                                    .child(hit.quote.clone()),
                            ),
                    );
                }
                if !hit.note.trim().is_empty() {
                    inner = inner.child(
                        v_flex()
                            .w_full()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_tertiary)
                                    .child(crate::i18n::t("批注")),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(12.5))
                                    .line_height(relative(1.6))
                                    .text_color(p.text_secondary)
                                    .child(hit.note.clone()),
                            ),
                    );
                }
                inner = inner.child(
                    h_flex()
                        .pt(px(4.))
                        .child(
                            h_flex()
                                .id("sp:v3:open-annotation")
                                .h(px(30.))
                                .px(px(12.))
                                .gap(px(6.))
                                .rounded(px(7.))
                                .bg(p.text)
                                .cursor_pointer()
                                .items_center()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.canvas)
                                .hover(|h| h.opacity(0.88))
                                .child(icon_el(IconName::Highlighter, 13., p.canvas))
                                .child(crate::i18n::t("定位到批注"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.panel_open_hit(selected, window, cx);
                                })),
                        ),
                );
            }
            PreviewHit::Folder(folder) => {
                inner = inner.child(
                    h_flex()
                        .items_center()
                        .gap(px(7.))
                        .child(
                            div()
                                .w(px(34.))
                                .h(px(34.))
                                .rounded(px(9.))
                                .bg(p.canvas)
                                .border_1()
                                .border_color(p.divider)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::Folder, 17., p.text_secondary)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(15.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .line_height(relative(1.4))
                                .text_color(p.text)
                                .child(single_line_text(&folder.name).into_owned()),
                        ),
                );
                let count = crate::i18n::tf(
                    "{images} 张图片",
                    &[("images", folder.item_count.to_string())],
                );
                let meta = if folder.path.trim().is_empty() {
                    count
                } else {
                    format!("{} · {}", folder.path.trim(), count)
                };
                inner = inner.child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child(meta),
                );
                inner = inner.child(
                    h_flex()
                        .pt(px(4.))
                        .child(
                            h_flex()
                                .id("sp:v3:open-folder")
                                .h(px(30.))
                                .px(px(12.))
                                .gap(px(6.))
                                .rounded(px(7.))
                                .bg(p.text)
                                .cursor_pointer()
                                .items_center()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.canvas)
                                .hover(|h| h.opacity(0.88))
                                .child(icon_el(IconName::FolderOpen, 13., p.canvas))
                                .child(crate::i18n::t("打开文件夹"))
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

enum PreviewHit {
    Title(ItemSummary),
    Body(BodyHit),
    Annotation(AnnotationHit),
    Folder(FolderHit),
}

#[cfg(test)]
#[path = "../../../tests/unit/search_panel_preview_tests.rs"]
mod tests;
