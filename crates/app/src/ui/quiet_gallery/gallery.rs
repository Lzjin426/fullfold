//! Quiet gallery gallery.

use super::*;

impl AppView {
    pub(crate) fn render_quiet_gallery(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        self.sync_quiet_layout();
        let toolbar = self.render_toolbar(window, cx);

        let mut area = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden();

        let header = self.render_quiet_header(cx);
        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .pt(px(52.))
            .child(header);

        match &self.quiet.phase {
            QuietGalleryPhase::Hidden => {
                body = body.child(quiet_center_state(
                    IconName::FolderSearch,
                    "没有可用的 Quiet 仓库",
                    "点侧栏「文件夹」右侧的 +，选择「导入 Quiet 仓库…」。",
                    &p,
                ));
            }
            QuietGalleryPhase::Loading => {
                let hint = match self.quiet.scan_progress {
                    Some(progress) if progress.phase == fullfold_core::quiet_gallery::ScanPhase::Walking => {
                        format!("正在遍历文件 · 已发现 {} 张图片", progress.images)
                    }
                    Some(progress) if progress.phase == fullfold_core::quiet_gallery::ScanPhase::ParsingDocs => {
                        format!(
                            "正在解析文档 {}/{} · 已发现 {} 张图片",
                            progress.docs_done, progress.docs_total, progress.images
                        )
                    }
                    Some(_) => "正在整理结果…".to_string(),
                    None => "只读取库内文档与 .assets 图片，不会写入 Quiet 库。".to_string(),
                };
                let cancel_hover = self.hover_value("qg:cancel-scan");
                let cancel = text_button(
                    &p,
                    "qg:cancel-scan",
                    TextButtonKind::Secondary,
                    cancel_hover,
                )
                .cursor_pointer()
                .child("取消扫描")
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qg:cancel-scan", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.quiet.cancel_auto = false;
                    this.cancel_quiet_scan();
                    this.quiet.pending = false;
                    this.quiet.phase = QuietGalleryPhase::Hidden;
                    cx.notify();
                }));
                body = body.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .child(icon_el(IconName::Loader, 28., p.text_tertiary))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_TITLE_M))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child("正在扫描 Quiet 仓库…"),
                        )
                        .child(
                            div()
                                .max_w(px(430.))
                                .text_center()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .line_height(relative(metrics::LH_BODY))
                                .text_color(p.text_tertiary)
                                .child(hint),
                        )
                        .child(cancel),
                );
            }
            QuietGalleryPhase::Error(message) => {
                body = body.child(quiet_center_state(
                    IconName::TriangleAlert,
                    "这个 Quiet 仓库暂时不可用",
                    message.as_str(),
                    &p,
                ));
            }
            QuietGalleryPhase::Ready(gallery) => {
                if self.quiet.rows.is_empty() {
                    body = body.child(quiet_center_state(
                        IconName::Images,
                        "这个 Quiet 仓库里还没有图片",
                        "在 Quiet 文档里插入图片后，点右上角刷新。",
                        &p,
                    ));
                } else {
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
                    let scroller = div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .px(px(GRID_PAD_X))
                        .child(list)
                        .child(Scrollbar::vertical(&self.quiet.scroll).viewport_from_layout());
                    body = body.child(scroller);
                    let _ = gallery;
                }
            }
        }

        area = area.child(body).child(toolbar);
        if matches!(self.quiet.phase, QuietGalleryPhase::Ready(_)) && !self.quiet.rows.is_empty()
        {
            area = area.child(self.render_view_dock(cx));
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

    /// 页头一行：「仓库名 · N 张」+ 库路径 + 刷新。
    pub(super) fn render_quiet_header(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let total = self.quiet.phase.total();
        let repo_name = self
            .active_quiet_repo()
            .map(|repo| repo.name.clone())
            .unwrap_or_else(|| "Quiet 图库".into());
        let root_text = self
            .quiet.root
            .as_ref()
            .map(|r| r.display().to_string())
            .or_else(|| self.active_quiet_repo().map(|repo| repo.path.clone()))
            .unwrap_or_default();
        let pending = self.quiet.pending;
        let refresh_hover = self.hover_value("qg:refresh");

        h_flex()
            .h(px(52.))
            .flex_shrink_0()
            .px(px(GRID_PAD_X))
            .gap(px(8.))
            .items_center()
            .child(quiet_icon_el(18., p.text_secondary))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(metrics::TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(repo_name),
            )
            .when_some(total, |d, total| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(format!("{total} 张")),
                )
            })
            .child(div().flex_1().min_w(px(8.)))
            .when(!root_text.is_empty(), |d| {
                d.child(
                    div()
                        .max_w(px(420.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(root_text),
                )
            })
            .child(
                div()
                    .id("qg:refresh")
                    .flex_shrink_0()
                    .w(px(28.))
                    .h(px(28.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, refresh_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!pending, |d| d.cursor_pointer())
                    .opacity(if pending { 0.45 } else { 1.0 })
                    .child(icon_el(
                        IconName::RefreshCw,
                        metrics::ICON_TOOLBAR,
                        if pending { p.text_tertiary } else { p.text_secondary },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qg:refresh", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if !this.quiet.pending {
                            if let NavSel::QuietRepo(id) = this.navigation.nav.clone() {
                                this.request_quiet_repo_scan(&id);
                                this.show_notice("正在刷新 Quiet 仓库…".into());
                            }
                        }
                        cx.notify();
                    })),
            )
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
        let card_h = if mode == 1 {
            quiet_row_tile_h(self.navigation.tile_scale)
        } else {
            tile_w
        };
        let rows = self.quiet.rows.clone();
        let flat = self.quiet.flat.clone();
        let visible = range.clone();
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());
        for row_ix in range {
            let Some(row) = rows.get(row_ix) else {
                out.push(div().into_any_element());
                continue;
            };
            if mode >= 2 {
                match flat.get(row.start) {
                    Some(image) => out.push(
                        self.render_quiet_list_row(row.start == 0, row.start, image.clone(), cx)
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
                self.render_quiet_cards_row(start, images, tile_w, card_h, cx)
                    .into_any_element(),
            );
        }
        // 可见行已先占用后台槽位；这里按滚动方向把未来一到两屏排进队列。
        let px = if mode >= 2 { 256 } else { 512 };
        self.quiet_prefetch_around(&visible, cols, px);
        out
    }

    /// 滚动方向预取：可见视口前后留 1–2 屏作为保留窗口，把滚动方向前方的图片
    /// 以低优先级排进缩略图队列；窗口外的排队请求取消（在途的少量照常完成并进缓存）。
    /// 必须在可见行渲染之后调用，让可见请求先占后台槽位。
    pub(super) fn quiet_prefetch_around(&mut self, visible: &std::ops::Range<usize>, cols: usize, px: u32) {
        let Some(root) = self.quiet.root.clone() else {
            return;
        };
        let rows = self.quiet.rows.clone();
        let flat = self.quiet.flat.clone();
        if rows.is_empty() || flat.is_empty() || visible.is_empty() {
            return;
        }
        let dir = self.quiet.thumbs.observe_visible(visible.start);
        let view_rows = visible.len().max(1);
        let ahead = (view_rows * 2).clamp(4, 12);
        let keep_lo_row = visible.start.saturating_sub(ahead);
        let keep_hi_row = (visible.end + ahead).min(rows.len());
        let keep_from = rows[keep_lo_row].start;
        let keep_to = (rows[keep_hi_row - 1].start + cols).min(flat.len());
        self.quiet.thumbs.cancel_outside(keep_from, keep_to);
        let (ahead_lo, ahead_hi) = if dir >= 0 {
            (visible.end, keep_hi_row)
        } else {
            (keep_lo_row, visible.start)
        };
        for row_ix in ahead_lo..ahead_hi {
            let start = rows[row_ix].start;
            let end = (start + cols).min(flat.len());
            for (i, image) in flat[start..end].iter().enumerate() {
                if image.ext() == "svg" {
                    continue;
                }
                let key = (image.abs_path(&root), px);
                self.quiet.thumbs
                    .request(&key, start + i, &self.bg, QuietThumbPriority::Prefetch);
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
        let mut row = h_flex().gap(px(QUIET_CARD_GAP)).items_start();
        for (i, image) in images.iter().enumerate() {
            let first = start == 0 && i == 0;
            row = row.child(self.quiet_card(image, first, start + i, card_w, card_h, cx));
        }
        row
    }
}
