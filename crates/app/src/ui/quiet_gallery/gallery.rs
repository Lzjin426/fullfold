//! Quiet gallery view.

use super::*;
use crate::masonry::owner_band;
use crate::{GRID_PAD_X, MASONRY_BAND, MarqueeDrag, TOP_SAFE_H};
use gpui_kit::component::v_virtual_list;

/// 全局悬浮工具栏只给其它外部只读图库使用：iCloud 照片由自身单行顶栏承载全部控件，
/// 绝不能再叠加绝对定位工具栏（会盖住视图切换/面包屑/右侧按钮并吞掉点击）。
pub(crate) fn quiet_global_toolbar_visible(apple_active: bool) -> bool {
    !apple_active
}

impl AppView {
    pub(crate) fn render_quiet_gallery(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let header_h = crate::ui::empty_state::PAGE_EMPTY_HEADER_H;
        let apple_active = self.is_apple_repo_active();
        if !apple_active {
            // iCloud 时间线使用自己的虚拟行模型，绝不再按普通 Quiet 网格全量排版。
            self.sync_quiet_layout();
        }
        let toolbar =
            quiet_global_toolbar_visible(apple_active).then(|| self.render_toolbar(window, cx));

        let mut area = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden();

        let mut body = v_flex().flex_1().min_h(px(0.));
        if apple_active {
            body = body.child(self.render_apple_gallery(window, cx));
        } else {
            let content = match &self.quiet.phase {
                QuietGalleryPhase::Hidden => quiet_center_state(
                    header_h,
                    IconName::FolderSearch,
                    crate::i18n::t("还没有挂载外部仓库"),
                    crate::i18n::t(
                        "点侧栏「外部仓库」右侧的 +，选择 Quiet 仓库、Obsidian 仓库、Eagle 图库或本机文件夹。",
                    ),
                    &p,
                    None,
                ),
                QuietGalleryPhase::Loading => self.render_quiet_loading(),
                QuietGalleryPhase::Paused => self.render_quiet_paused(cx),
                QuietGalleryPhase::Error(message) => quiet_center_state(
                    header_h,
                    IconName::TriangleAlert,
                    crate::i18n::t("这个外部仓库暂时不可用"),
                    message.as_str(),
                    &p,
                    None,
                ),
                QuietGalleryPhase::Ready(_) => {
                    let filter = &self.quiet.folder_filter;
                    if filter.active() && !filter.results_applied && filter.pending {
                        quiet_center_state(
                            header_h,
                            IconName::Loader,
                            crate::i18n::t("正在跨文件夹筛选…"),
                            "",
                            &p,
                            None,
                        )
                    } else if filter.active() && self.quiet.flat.is_empty() {
                        let (hint, detail) = if filter.eagle_folder.is_some() {
                            (
                                crate::i18n::t("这个 Eagle 文件夹里还没有可用素材"),
                                crate::i18n::t(
                                    "原件缺失或文件夹为空；切换其他文件夹或刷新后再看。",
                                ),
                            )
                        } else {
                            (
                                crate::i18n::t("没有匹配所选标签的图片"),
                                crate::i18n::t(
                                    "当前仅筛选已挂载的本机文件夹；清除筛选可回到原目录与位置。",
                                ),
                            )
                        };
                        quiet_center_state(header_h, IconName::ListFilter, hint, detail, &p, None)
                    } else if self.quiet.flat.is_empty() {
                        let (hint, detail) = match self.active_quiet_repo().map(|repo| repo.kind) {
                            Some(fullfold_core::config::settings::ExternalRepoKind::Quiet) => (
                                crate::i18n::t("这个外部仓库里还没有图片"),
                                crate::i18n::t("在 Quiet 文档里插入图片后，点右上角刷新。"),
                            ),
                            Some(fullfold_core::config::settings::ExternalRepoKind::Obsidian) => (
                                crate::i18n::t("这个 Obsidian 库里还没有图片"),
                                crate::i18n::t(
                                    "素材/附件目录或库内暂未发现图片；换一个库或点右上角刷新。",
                                ),
                            ),
                            Some(fullfold_core::config::settings::ExternalRepoKind::Eagle) => (
                                crate::i18n::t("这个 Eagle 图库里还没有可用素材"),
                                crate::i18n::t(
                                    "素材原件缺失或暂未发现图片；补全原件后点右上角刷新。",
                                ),
                            ),
                            _ => (
                                crate::i18n::t("这个文件夹里还没有图片"),
                                crate::i18n::t("换一个含图片的目录，或点右上角刷新重新扫描。"),
                            ),
                        };
                        quiet_center_state(header_h, IconName::Images, hint, detail, &p, None)
                    } else {
                        self.render_quiet_grid(cx)
                    }
                }
            };
            if let Some(notice) = self.quiet.offline_notice.clone() {
                let retry_key = "qg:offline-retry";
                let retry_hover = self.hover_value(retry_key);
                let retry = text_button(&p, retry_key, TextButtonKind::Primary, retry_hover)
                    .cursor_pointer()
                    .child(crate::i18n::t("重新连接"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qg:offline-retry", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let id = match &this.navigation.nav {
                            crate::NavSel::QuietRepo(id) => Some(id.clone()),
                            _ => this.quiet.loaded_repo.clone(),
                        };
                        if let Some(id) = id {
                            this.quiet.thumbs.clear_cloud();
                            this.request_quiet_repo_refresh(&id);
                        }
                        cx.notify();
                    }))
                    .into_any_element();
                // 顶部悬浮工具栏占据 TOP_SAFE_H；横幅必须让出该安全区，按钮才不被工具栏
                // 拦截真实点击（与筛选范围条 / 网格首行同一头部常量）。
                body = body.child(
                    h_flex()
                        .id("qg:offline-banner")
                        .flex_shrink_0()
                        .mx(px(16.))
                        .mt(px(TOP_SAFE_H))
                        .px(px(16.))
                        .py(px(9.))
                        .gap(px(8.))
                        .rounded(px(9.))
                        .bg(p.subtle)
                        .items_center()
                        .child(icon_el(IconName::CloudOff, 15., p.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .child(notice),
                        )
                        .child(retry),
                );
            }
            body = body.child(content);
        }

        let batch_visible = self.quiet_gallery_active()
            && !self.apple_display_unverified() && self.quiet.selection.len() > 1;
        if !apple_active && !batch_visible {
            body = body.child(self.render_view_dock(cx));
        }
        area = area.child(body);
        if let Some(toolbar) = toolbar {
            area = area.child(toolbar);
        }

        // 跨文件夹筛选范围条：显示作用来源、已选标签、结果数与清除入口。
        if let Some(filter_bar) = self.render_quiet_filter_bar(cx) {
            area = area.child(filter_bar);
        }

        // 多选浮动操作条：批量导入所选图片。
        if batch_visible {
            area = area.child(self.render_quiet_batch_bar(apple_active, cx));
        }

        // 导入进度细线（与图库一致）。
        if let Some(im) = &self.interaction.import {
            let frac = im.progress.clamp(0.0, 1.0);
            let width = (self.collection.content_w.max(60.0)) * frac;
            area = area.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.5))
                    .bg(p.subtle)
                    .child(div().h_full().bg(p.accent).w(px(width))),
            );
        }
        area
    }

    fn render_quiet_loading(&mut self) -> Div {
        let p = self.palette;
        // 只有「首次全新接入且磁盘上还没有任何缓存」才会走到这里：
        // 用与真实瀑布流同尺寸的柔和骨架占位；扫描进度、停止入口统一由右上角
        // 轻量浮卡呈现（不遮挡骨架或切换仓库）。
        let content_w = (self.collection.content_w - GRID_PAD_X * 2.0).max(240.0);
        let (_, cols, _) =
            quiet_layout_metrics(self.collection.content_w, 0, self.navigation.tile_scale);
        let gap = QUIET_CARD_GAP;
        let tile_w =
            ((content_w - gap * cols.saturating_sub(1) as f32) / cols.max(1) as f32).max(72.0);
        let ratios = [0.78f32, 1.32, 0.92, 1.55, 0.7, 1.12, 0.86, 1.45];
        let mut grid = v_flex().gap(px(gap)).pt(px(10.));
        for row_ix in 0..7 {
            let mut row = h_flex().gap(px(gap)).items_start();
            for col_ix in 0..cols {
                let ratio = ratios[(row_ix * cols + col_ix) % ratios.len()];
                let h = (tile_w * ratio).clamp(72., 420.);
                row = row.child(skeleton::skeleton_block(
                    &p,
                    tile_w,
                    h,
                    crate::palette::RADIUS_CARD,
                    0.35,
                ));
            }
            grid = grid.child(row);
        }
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .pt(px(TOP_SAFE_H))
            .px(px(GRID_PAD_X))
            .child(grid)
    }

    /// 手动取消扫描后的专属态：不误报「没有可用的仓库」，直接给重新扫描。
    fn render_quiet_paused(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let retry_hover = self.hover_value("qg:resume-scan");
        let retry = text_button(&p, "qg:resume-scan", TextButtonKind::Primary, retry_hover)
            .cursor_pointer()
            .child(crate::i18n::t("重新扫描"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("qg:resume-scan", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let crate::NavSel::QuietRepo(id) = this.navigation.nav.clone() {
                    this.quiet.thumbs.clear_cloud();
                    this.request_quiet_repo_refresh(&id);
                }
                cx.notify();
            }))
            .into_any_element();
        quiet_center_state(
            crate::ui::empty_state::PAGE_EMPTY_HEADER_H,
            IconName::CirclePause,
            crate::i18n::t("已暂停扫描"),
            crate::i18n::t("这个外部仓库很大，扫描已按你的操作暂停；随时可以继续。"),
            &p,
            Some(retry),
        )
    }

    pub(super) fn render_quiet_grid(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let this = cx.entity();
        let rows = self.quiet.sizes.clone();
        let list = v_virtual_list(
            this,
            "quiet-gallery-list",
            rows,
            move |app, range, window, cx| app.render_quiet_row_range(range, window, cx),
        )
        .track_scroll(&self.quiet.scroll)
        .size_full();

        let grid_area = div()
            .id("quiet-grid-area")
            .relative()
            .flex_1()
            .min_h(px(0.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.navigation.context_menu = None;
                    let additive =
                        ev.modifiers.control || ev.modifiers.platform || ev.modifiers.shift;
                    this.quiet.marquee = None;
                    this.quiet.marquee_anchor = Some((
                        ev.position,
                        if additive {
                            this.quiet.selection.clone()
                        } else {
                            Vec::new()
                        },
                    ));
                    if !additive {
                        this.clear_quiet_selection(cx);
                    }
                }),
            )
            .on_drag(MarqueeDrag, |_, _, _, cx| cx.new(|_| EmptyDragGhost))
            .on_drag_move::<MarqueeDrag>(cx.listener(
                |this, ev: &DragMoveEvent<MarqueeDrag>, _, cx| {
                    this.on_quiet_drag_move(ev, cx);
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_quiet_marquee(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_quiet_marquee(cx)),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.quiet.marquee_anchor.is_some()
                    && ev.pressed_button != Some(MouseButton::Left)
                {
                    this.finish_quiet_marquee(cx);
                }
            }))
            .child(list)
            .child(Scrollbar::vertical(&self.quiet.scroll).viewport_from_layout());

        let grid_area = if let Some(m) = self.quiet.marquee.as_ref().filter(|m| m.active) {
            let x0 = m.start.x.min(m.current.x) - m.bounds.origin.x;
            let y0 = m.start.y.min(m.current.y) - m.bounds.origin.y;
            let w = (m.start.x.max(m.current.x) - m.start.x.min(m.current.x)).max(px(1.));
            let h = (m.start.y.max(m.current.y) - m.start.y.min(m.current.y)).max(px(1.));
            grid_area.child(
                div()
                    .absolute()
                    .left(x0)
                    .top(y0)
                    .w(w)
                    .h(h)
                    .rounded(px(4.))
                    .bg(crate::palette::alpha_mul(p.accent, 0.10))
                    .border_1()
                    .border_color(crate::palette::alpha_mul(p.accent, 0.85)),
            )
        } else {
            grid_area
        };

        v_flex()
            .flex_1()
            .min_h(px(0.))
            .px(px(GRID_PAD_X))
            .child(grid_area)
    }

    /// 多选浮动条：批量「导入所选 N 张到图库」。
    fn render_quiet_batch_bar(&mut self, apple: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let count = self.quiet.selection.len();
        let hover = self.hover_value("qg:batch-import");
        let clear_hover = self.hover_value("qg:batch-clear");
        h_flex().absolute().left_0().right_0().justify_center()
            .bottom(px(if apple { super::apple_footer::APPLE_FOOTER_H + metrics::SPACE_8 } else { metrics::SPACE_16 }))
            .child(h_flex()
            .h(px(42.))
            .px(px(5.))
            .gap(px(4.))
            .rounded(px(crate::palette::RADIUS_PILL))
            .occlude()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .items_center()
            .shadow(crate::ui::widgets::pill_shadow(p.is_dark))
            .child(
                div()
                    .flex_1()
                    .pl(px(6.))
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::tf(
                        "已选 {count} 项",
                        &[("count", format!("{}", count))],
                    )),
            )
            .child(
                div()
                    .id("qg:batch-import").relative()
                    .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "qg:batch-import".into()))
                    .h(px(30.))
                    .px(px(12.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(if hover > 0.01 {
                        crate::palette::mix(p.text, p.canvas, 0.1 * hover)
                    } else {
                        p.text
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .child(icon_el(IconName::Download, 12., p.canvas))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.canvas)
                            .child(crate::i18n::t("导入到图库")),
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qg:batch-import", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(r) = this.navigation.tile_rects.get_visible("qg:batch-import", this.viewport_w, this.viewport_h) {
                            this.open_quiet_batch_menu(point(px(r.x), px(r.y)), cx);
                        }
                    })),
            )
            .child(
                div()
                    .id("qg:batch-clear")
                    .mr(px(2.))
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(13.))
                    .bg(crate::palette::alpha_mul(p.hover, clear_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 12., p.text_secondary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qg:batch-clear", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.clear_quiet_selection(cx);
                    })),
            ))
    }

    pub(super) fn render_quiet_row_range(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let _ = window;
        let mode = self.quiet.layout_key.0;
        let cols = if mode >= 2 {
            1
        } else {
            self.quiet.layout_key.1.max(1)
        };
        let tile_w = self.quiet.layout_key.3 as f32 / 2.0;
        let row_h = if mode == 1 {
            quiet_row_tile_h(self.navigation.tile_scale)
        } else {
            tile_w
        };
        let rows = self.quiet.rows.clone();
        let flat = self.quiet.flat.clone();
        let bands = self.quiet.bands.clone();
        // 快速换屏先淘汰旧可见/预取排队项，给新可见请求腾出 96 槽位（在途不撤回）。
        if !flat.is_empty() && !range.is_empty() {
            let per_row = if mode == 0 {
                cols.max(1) * 2
            } else {
                cols.max(1)
            };
            let keep_from = range.start.saturating_mul(per_row).min(flat.len());
            let keep_to = range.end.saturating_mul(per_row).min(flat.len());
            self.quiet.thumbs.cancel_outside(keep_from, keep_to);
        }
        let visible = range.clone();
        // 虚拟列表给的 range.start 就是首个可见带；跨带卡片只在这个带里渲染一次。
        let first_visible_band = range.start;
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());
        for row_ix in range {
            let Some(row) = rows.get(row_ix) else {
                out.push(div().into_any_element());
                continue;
            };
            if mode == 0 {
                let band_y = row_ix as f32 * MASONRY_BAND;
                let band_h = self
                    .quiet
                    .sizes
                    .get(row_ix)
                    .map(|s| s.height.as_f32())
                    .unwrap_or(MASONRY_BAND);
                let mut band = div().relative().w_full().h(px(band_h));
                for card in bands.get(row_ix).into_iter().flatten() {
                    // 候选来自相交带；只有归属当前带的那一份才绘制，确保跨带卡片
                    // 在原带被裁掉后仍由首可见带接住，且绝不重复叠加。
                    if owner_band(card.y, card.h, first_visible_band) != Some(row_ix) {
                        continue;
                    }
                    let Some(image) = flat.get(card.ix) else {
                        continue;
                    };
                    band = band.child(
                        div()
                            .absolute()
                            .left(px(card.x))
                            .top(px(card.y - band_y))
                            .child(self.quiet_card(image, card.ix, tile_w, card.h, cx)),
                    );
                }
                out.push(band.into_any_element());
                continue;
            }
            if row.start == usize::MAX {
                out.push(div().into_any_element());
                continue;
            }
            if mode >= 2 {
                match flat.get(row.start) {
                    Some(image) => out.push(
                        self.render_quiet_list_row(row.start, image.clone(), cx)
                            .into_any_element(),
                    ),
                    None => out.push(div().into_any_element()),
                }
                continue;
            }
            let start = row.start;
            let end = (start + cols).min(flat.len());
            let images: Vec<QuietImage> = flat
                .get(start..end)
                .map(|slice| slice.to_vec())
                .unwrap_or_default();
            out.push(
                self.render_quiet_cards_row(start, images, tile_w, row_h, cx)
                    .into_any_element(),
            );
        }
        // 可见行已先占用后台槽位；这里按滚动方向把未来一到两屏排进队列。
        let px = if mode >= 2 { 256 } else { 512 };
        self.quiet_prefetch_around(&visible, mode, cols, px);
        self.apple_auto_observe_screen(cx);
        out
    }

    /// 滚动方向预取：窗口外的排队请求取消（在途的少量照常完成并进缓存）。
    pub(super) fn quiet_prefetch_around(
        &mut self,
        visible: &std::ops::Range<usize>,
        mode: u8,
        cols: usize,
        px: u32,
    ) {
        let flat = self.quiet.flat.clone();
        if flat.is_empty() || visible.is_empty() {
            return;
        }
        let dir = self.quiet.thumbs.observe_visible(visible.start);
        let view_rows = visible.len().max(1);
        let ahead = (view_rows * 2).clamp(4, 12);
        let first_ix = visible.start.saturating_sub(ahead);
        let last_ix = visible.end.saturating_add(ahead);
        let (keep_from, keep_to) = if mode == 0 {
            let per_band = cols.max(1) * 2;
            (
                first_ix.saturating_mul(per_band).min(flat.len()),
                (last_ix.saturating_add(1))
                    .saturating_mul(per_band)
                    .min(flat.len()),
            )
        } else {
            (
                first_ix.saturating_mul(cols.max(1)).min(flat.len()),
                (last_ix.saturating_add(1))
                    .saturating_mul(cols.max(1))
                    .min(flat.len()),
            )
        };
        self.quiet.thumbs.cancel_outside(keep_from, keep_to);
        let (ahead_lo, ahead_hi) = if dir >= 0 {
            (visible.end, last_ix)
        } else {
            (first_ix, visible.start)
        };
        for row_ix in ahead_lo..ahead_hi {
            let (lo, hi) = if mode == 0 {
                let per_band = cols.max(1) * 2;
                (row_ix * per_band, (row_ix + 1) * per_band)
            } else {
                (row_ix * cols.max(1), (row_ix + 1) * cols.max(1))
            };
            for ix in lo.min(flat.len())..hi.min(flat.len()) {
                let image = &flat[ix];
                if !image.is_apple_photo() && image.ext() == "svg" {
                    continue;
                }
                let Some(root) = self.quiet.item_root(ix) else {
                    continue;
                };
                let key = (image.thumb_source(&root), px);
                self.quiet
                    .thumbs
                    .request(&key, ix, &self.bg, QuietThumbPriority::Prefetch);
            }
        }
    }

    pub(super) fn render_quiet_cards_row(
        &mut self,
        start: usize,
        images: Vec<QuietImage>,
        card_w: f32,
        card_h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = h_flex()
            .gap(px(QUIET_CARD_GAP))
            .items_start()
            .h(px(card_h + QUIET_CARD_GAP));
        for (i, image) in images.iter().enumerate() {
            row = row.child(self.quiet_card(image, start + i, card_w, card_h, cx));
        }
        row
    }
}

/// 空内容拖影：框选只需要类型标记，不画跟手缩略图。
struct EmptyDragGhost;

impl Render for EmptyDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl AppView {
    /// Apple 标签行已经为悬浮工具栏留位，网格只需正常间距。
    pub(crate) fn quiet_top_safe(&self) -> f32 {
        if self.is_apple_repo_active() {
            crate::GRID_GAP
        } else {
            TOP_SAFE_H + super::filter::quiet_filter_top_extra(&self.quiet.folder_filter)
        }
    }
}
