//! Content tiles.

use super::*;
use crate::ui::compare_window::DragOutPayload;

/// 图库卡片圆角：对齐最新主稿 10px，仅作用于图库卡片，不改右栏共享令牌。
const GALLERY_CARD_RADIUS: f32 = 10.0;

/// 卡片尺寸角标是离散悬停层：只看当前真实悬停卡片，绝不随 hover 淡出浮点延迟残留。
pub(crate) fn tile_size_badge_visible(hovered: bool, is_article: bool) -> bool {
    hovered && !is_article
}

/// 判断图库卡片是否属于动图（O(1) 扩展名 + 内存探针缓存，零额外磁盘 IO）。
pub(crate) fn is_animated_tile_ext(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "gif" | "apng")
}

impl AppView {
    pub(crate) fn tile(
        &mut self,
        ix: usize,
        item: &ItemSummary,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let id = item.id.clone();
        let key = format!("tile:{id}");
        let selected = self.collection.selection.iter().any(|s| s == &id);
        let hover = self.hover_value(&key);

        // 安全读取色板（修复全透明 PNG 色板为空时直接 Panic 的致命 Bug）
        let base = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let second = item.palette.get(1).map(|c| hex_to_hsla(c)).unwrap_or(base);
        let placeholder_bg = mix(base, second, 0.25);

        let size_text = if item.origin.is_some() {
            crate::state::external_search::source_badge(
                item.origin.as_ref().expect("checked origin"),
            )
        } else {
            format!("{}×{}", item.width, item.height)
        };
        let external_badge = item
            .origin
            .as_ref()
            .map(crate::state::external_search::source_badge);
        let thumb = if item.origin.is_some() {
            self.external_thumb_for(item, 512)
        } else {
            self.thumb_for(&id, 512)
        };
        let layer = self.thumb_slot_plan(&id, thumb.as_deref(), cx);
        let fade = self.card_fade(&id, layer.reveal_ready);
        let presentation = &layer.presentation;
        let transparent_thumb = crate::transparency::thumb_shows_transparent_surface(thumb.as_deref());
        let grid_surface = crate::palette::thumb_grid_surface(p.is_dark);
        let grid_border = crate::palette::thumb_grid_border(p.is_dark);
        let drag_payload = if item.origin.is_some() {
            DragItems { ids: Vec::new() }
        } else {
            self.make_drag_payload(&id)
        };
        let is_image = item.kind == ItemKind::Image;
        let drag_owner = cx.weak_entity();
        let drag_thumb = thumb.clone();
        let ghost_cache = self.library.image_cache.clone();
        let drag_bg = placeholder_bg;
        let drag_border = p.card_border;
        let drag_badge = p.badge;
        let drag_w = self.collection.tile_w;
        let drag_h = height;
        let _ = window;

        // 主稿 10px 卡片圆角；选中态蓝外框 2px + 1.5px 纸色留缝，不把勾选角标带给单选。
        let inner_radius = if selected {
            GALLERY_CARD_RADIUS - 3.5
        } else {
            GALLERY_CARD_RADIUS
        };
        let media_radius = if selected {
            inner_radius
        } else {
            inner_border_radius(GALLERY_CARD_RADIUS, 1.0)
        };
        let is_article = item.kind == ItemKind::Article;
        let is_video = item.kind == ItemKind::Video;
        let video_duration = fullfold_core::quiet_gallery::format_duration_ms(item.duration_ms)
            .unwrap_or_else(|| crate::i18n::t("视频").to_string());
        let badge_visible =
            tile_size_badge_visible(self.collection.hovered_gallery_item == Some(ix), is_article);
        let article_meta = if is_article {
            self.article_meta_for(&id)
        } else {
            None
        };
        let base_inner = if is_article {
            // 文章卡：封面（有则用）+ 底部标题两行截断与来源行；尺寸与图片卡一致。
            // 一律使用 512 静态缩略图：绝不把 cover.gif 等动图原图喂进列表解码（数百帧会吃 GB 内存）。
            let has_cover = article_meta
                .as_ref()
                .and_then(|m| m.cover.as_ref())
                .is_some();
            let mut meta_parts: Vec<String> = Vec::new();
            if let Some(m) = &article_meta {
                if let Some(site) = site_name(m.source_url.as_deref()) {
                    meta_parts.push(site);
                }
                if let Some(author) = m.author.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    meta_parts.push(author.to_string());
                }
                if m.reading_min > 0 {
                    meta_parts.push(crate::i18n::tf(
                        "{} 分钟",
                        &[("0", format!("{}", m.reading_min))],
                    ));
                }
            }
            let mut meta_text = meta_parts.join(" · ");
            if meta_text.is_empty() {
                meta_text = crate::i18n::t("文章").to_string();
            }
            div()
                .relative()
                .size_full()
                .rounded(px(inner_radius))
                .when(!has_cover || layer.show_backdrop || transparent_thumb, |d| {
                    d.bg(if transparent_thumb { grid_surface } else { placeholder_bg })
                })
                .when(!selected, |d| {
                    d.border_1().border_color(if transparent_thumb { grid_border } else { p.card_border })
                })
                .overflow_hidden()
                .children(if has_cover {
                    crate::ui::thumb_layers::layered_thumb(
                        thumb.as_deref(),
                        presentation,
                        &self.library.image_cache,
                        media_radius,
                        false,
                        ObjectFit::Cover,
                    )
                } else {
                    Vec::new()
                })
                .child(
                    div()
                        .absolute()
                        .bottom(px(0.))
                        .left(px(0.))
                        .right(px(0.))
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .rounded_b(px(media_radius))
                        .when(has_cover, |d| d.bg(hsla(0., 0., 0., 0.52)))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_TITLE_M))
                                .font_weight(FontWeight::SEMIBOLD)
                                .line_height(relative(metrics::LH_OBJECT))
                                .line_clamp(2)
                                .text_color(if has_cover { white() } else { p.text })
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(if has_cover {
                                    hsla(0., 0., 1., 0.72)
                                } else {
                                    p.text_tertiary
                                })
                                .text_ellipsis()
                                .child(meta_text),
                        ),
                )
        } else {
            div()
                .relative()
                .size_full()
                .rounded(px(inner_radius))
                .when(layer.show_backdrop || transparent_thumb, |d| {
                    d.bg(if transparent_thumb { grid_surface } else { placeholder_bg })
                })
                .when(!selected, |d| {
                    d.border_1().border_color(if transparent_thumb { grid_border } else { p.card_border })
                })
                .overflow_hidden()
                .children(crate::ui::thumb_layers::layered_thumb(
                    thumb.as_deref(),
                    presentation,
                    &self.library.image_cache,
                    media_radius,
                    false,
                    ObjectFit::Cover,
                ))
                .when(is_video, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(7.))
                            .bottom(px(7.))
                            .h(px(20.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .bg(hsla(0., 0., 0., 0.68))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon_el(IconName::Play, 10., hsla(0., 0., 1., 0.96)))
                            .child(
                                div()
                                    .text_size(px(metrics::TEXT_BADGE))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(0., 0., 1., 0.96))
                                    .child(video_duration.clone()),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(40.))
                                    .h(px(40.))
                                    .rounded(px(20.))
                                    .bg(hsla(0., 0., 0., 0.46))
                                    .border_1()
                                    .border_color(hsla(0., 0., 1., 0.36))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon_el(IconName::Play, 18., hsla(0., 0., 1., 0.96))),
                            ),
                    )
                })
        };
        // 外部只读结果的来源角标：始终可见，明确来源类型与仓库名。
        let has_external_badge = external_badge.is_some();
        let base_inner = base_inner.children(external_badge.map(|label| {
            div()
                .absolute()
                .top(px(7.))
                .left(px(7.))
                .max_w(px(160.))
                .h(px(18.))
                .px(px(6.))
                .rounded(px(6.))
                .bg(p.badge)
                .flex()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(metrics::TEXT_BADGE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(0., 0., 1., 0.94))
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label),
                )
        }));
        let multi_selected = selected && self.collection.selection.len() > 1;
        let is_animated_tile = is_image
            && (is_animated_tile_ext(&item.ext)
                || self.library.orig_cache.get(&item.id).is_some_and(|path| {
                    matches!(
                        crate::animated_images::cached_animated_probe(path).map(|probe| probe.state),
                        Some(crate::media_sniff::AnimationState::Animated(_))
                    )
                }));
        let can_peek =
            item.origin.is_none() && (is_image || is_video) && self.space == AppSpace::Gallery;
        let inner = base_inner
            .when(is_animated_tile && !has_external_badge && !multi_selected, |d| {
                d.child(crate::ui::widgets::animated_corner_badge(7., 7.))
            })
            .when(
                crate::state::apple_live::shows_library_card_live_badge(item, multi_selected),
                |d| d.child(crate::ui::widgets::animated_corner_badge(7., 7.)),
            )
            .when(multi_selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .w(px(19.))
                        .h(px(19.))
                        .rounded(px(9.5))
                        .bg(p.accent)
                        .border_1()
                        .border_color(hsla(0., 0., 1., 0.9))
                        .flex()
                        .items_center()
                        .justify_center()
                        .shadow(crate::ui::widgets::seg_thumb_shadow(p.is_dark))
                        .child(icon_el(IconName::Check, metrics::ICON_INLINE, white())),
                )
            })
            .child(crate::ui::shared::tile_rects::tile_rect_probe(
                &self.navigation.tile_rects,
                format!("g:{id}"),
            ))
            .when(badge_visible, |d| {
                d.child(
                    h_flex()
                        .id(format!("tile:peek:{id}"))
                        .absolute()
                        .bottom(px(7.))
                        .right(px(7.))
                        .h(px(20.))
                        .px(px(6.))
                        .gap(px(4.))
                        .rounded(px(6.))
                        .bg(p.badge)
                        .opacity(hover.min(1.0) * 0.92)
                        .items_center()
                        .when(can_peek, |b| b.cursor_pointer())
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_BADGE))
                                .text_color(hsla(0., 0., 1., 0.92))
                                .child(size_text),
                        )
                        .when(can_peek, |b| {
                            b.child(icon_el(IconName::Expand, 10.5, hsla(0., 0., 1., 0.92)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_quicklook_from_gallery(ix, window, cx);
                                    cx.notify();
                                }))
                        }),
                )
            });

        let exit = self
            .presentation
            .card_exit
            .visual(&id, Instant::now())
            .unwrap_or(ExitVisual::NONE);
        let exit_w = (self.collection.tile_w * exit.scale).max(1.0);
        let exit_h = (height * exit.scale).max(1.0);
        let exit_dx = (self.collection.tile_w - exit_w) * 0.5;
        let mut tile = div()
            .id(format!("tile-{id}"))
            .relative()
            .w(px(exit_w))
            .h(px(exit_h))
            .left(px(exit_dx))
            .top(px(exit.shift_y))
            .rounded(px(GALLERY_CARD_RADIUS))
            .when(selected, |d| {
                d.bg(p.canvas).p(px(1.5)).border_2().border_color(p.accent)
            })
            .opacity(fade * exit.opacity)
            .when(hover > 0.01 && !selected, |d| {
                d.shadow(crate::ui::shared::pill::tile_hover_shadow(p.is_dark, hover))
            })
            .cursor_pointer()
            .child(inner)
            .on_drag(drag_payload, move |d, offset, window, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(drag_w, drag_h);
                DragThumbGhost {
                    w,
                    h,
                    pad_x,
                    pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    thumb: drag_thumb.clone(),
                    bg: drag_bg,
                    border: drag_border,
                    badge: drag_badge,
                    count: d.ids.len(),
                    image_cache: ghost_cache.clone(),
                    native_preview: false,
                }
                .start(
                    (is_image && d.ids.len() == 1).then(|| DragOutPayload::Library(d.ids.clone())),
                    None,
                    offset,
                    &drag_owner,
                    window,
                    cx,
                )
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    if this.space == AppSpace::Gallery {
                        if *h {
                            this.collection.hovered_gallery_item = Some(ix);
                        } else if this.collection.hovered_gallery_item == Some(ix) {
                            this.collection.hovered_gallery_item = None;
                        }
                    }
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_mouse_down(ix, ev, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_right_click(ix, ev.position, window, cx);
                }),
            );
        #[cfg(feature = "devtools")]
        if ix == 0 {
            tile = tile.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.gallery_tile_first.clone(),
            ));
        }
        tile
    }

    /// 列表视图轻量列头：名称 / 尺寸 / 大小 / 日期，列数与宽度与 `list_row` 同源对齐。
    pub(super) fn list_header(&self) -> Div {
        let p = self.palette;
        let mut row = h_flex()
            .w_full()
            .h(px(LIST_HEADER_H))
            .px(px(LIST_PAD_X))
            .gap(px(LIST_COL_GAP))
            .items_center()
            .child(div().w(px(LIST_THUMB_W)).flex_shrink_0());
        for (label, width) in list_columns() {
            let cell = div()
                .whitespace_nowrap()
                .text_size(px(metrics::TEXT_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child(label);
            row = row.child(match width {
                // 日期列固定完整宽度（单行不折行）；尺寸/大小列窄窗可收缩省略，标题弹性占满。
                Some(w) if w >= LIST_DATE_W => cell.w(px(w)).flex_shrink_0(),
                Some(w) => cell
                    .w(px(w))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_ellipsis(),
                None => cell.flex_1().min_w(px(0.)),
            });
        }
        v_flex()
            .w_full()
            .h_full()
            .justify_end()
            .child(row)
            .child(div().mx(px(LIST_PAD_X)).h(px(1.)).bg(p.divider))
    }

    pub(super) fn list_row(
        &mut self,
        ix: usize,
        item: ItemSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let id = item.id.clone();
        let key = format!("row:{id}");
        let selected = self.collection.selection.iter().any(|s| s == &id);
        let hover = self.hover_value(&key);
        let bg = if selected {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        let thumb_color = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let external_badge = item
            .origin
            .as_ref()
            .map(crate::state::external_search::source_badge);
        let thumb = if item.origin.is_some() {
            self.external_thumb_for(&item, 512)
        } else {
            self.thumb_for(&id, 512)
        };
        let layer = self.thumb_slot_plan(&id, thumb.as_deref(), cx);
        let fade = self.card_fade(&id, layer.reveal_ready);
        let presentation = &layer.presentation;
        let transparent_thumb = crate::transparency::thumb_shows_transparent_surface(thumb.as_deref());
        let drag_payload = if item.origin.is_some() {
            DragItems { ids: Vec::new() }
        } else {
            self.make_drag_payload(&id)
        };
        let is_image = item.kind == ItemKind::Image;
        let drag_owner = cx.weak_entity();
        let drag_thumb = thumb.clone();
        let ghost_cache = self.library.image_cache.clone();
        let drag_bg = thumb_color;
        let drag_border = p.card_border;
        let drag_badge = p.badge;
        let is_video = item.kind == ItemKind::Video;
        let dims_label = if let Some(badge) = &external_badge {
            badge.clone()
        } else if item.kind == ItemKind::Article {
            match self.article_meta_for(&id) {
                Some(meta) if meta.reading_min > 0 => {
                    crate::i18n::tf("文章 · {} 分钟", &[("0", format!("{}", meta.reading_min))])
                }
                _ => crate::i18n::t("文章").to_string(),
            }
        } else if is_video {
            fullfold_core::quiet_gallery::format_duration_ms(item.duration_ms)
                .unwrap_or_else(|| crate::i18n::t("视频").to_string())
        } else {
            format!("{} × {}", item.width, item.height)
        };
        let _ = window;

        let exit = self
            .presentation
            .card_exit
            .visual(&id, Instant::now())
            .unwrap_or(ExitVisual::NONE);
        h_flex()
            .id(format!("listrow-{id}"))
            .relative()
            .top(px(exit.shift_y))
            .opacity(exit.opacity)
            .w_full()
            .h(px(46.))
            .px(px(LIST_PAD_X))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .gap(px(LIST_COL_GAP))
            .items_center()
            .bg(bg)
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .w(px(LIST_THUMB_W))
                    .h(px(LIST_THUMB_W))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .when(layer.show_backdrop || transparent_thumb, |d| {
                        d.bg(if transparent_thumb {
                            crate::palette::thumb_grid_surface(p.is_dark)
                        } else {
                            thumb_color
                        })
                    })
                    .border_1()
                    .border_color(if transparent_thumb {
                        crate::palette::thumb_grid_border(p.is_dark)
                    } else {
                        p.card_border
                    })
                    .overflow_hidden()
                    .children(crate::ui::thumb_layers::layered_thumb(
                        thumb.as_deref(),
                        presentation,
                        &self.library.image_cache,
                        inner_border_radius(6.0, 1.0),
                        false,
                        ObjectFit::Cover,
                    ))
                    .when(is_video, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(2.))
                                .bottom(px(2.))
                                .w(px(15.))
                                .h(px(15.))
                                .rounded(px(4.))
                                .bg(hsla(0., 0., 0., 0.68))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::Play, 9., hsla(0., 0., 1., 0.96))),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .whitespace_nowrap()
                    .text_size(px(13.))
                    .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                    .text_color(p.text)
                    .text_ellipsis()
                    .child(item.title.clone()),
            )
            .child(
                div()
                    .w(px(LIST_DIMS_W))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(dims_label),
            )
            .child(
                div()
                    .w(px(LIST_SIZE_W))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(fmt_size(item.bytes)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(LIST_DATE_W))
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(fmt_date_cn(item.added_at)),
            )
            .on_drag(drag_payload, move |d, offset, window, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(34., 34.);
                DragThumbGhost {
                    w,
                    h,
                    // 34px 缩略图在 46px 行内垂直居中（上下各 6），左内边距 10。
                    pad_x: 10. + pad_x,
                    pad_y: 6. + pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    thumb: drag_thumb.clone(),
                    bg: drag_bg,
                    border: drag_border,
                    badge: drag_badge,
                    count: d.ids.len(),
                    image_cache: ghost_cache.clone(),
                    native_preview: false,
                }
                .start(
                    (is_image && d.ids.len() == 1).then(|| DragOutPayload::Library(d.ids.clone())),
                    None,
                    offset,
                    &drag_owner,
                    window,
                    cx,
                )
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    if this.space == AppSpace::Gallery {
                        if *h {
                            this.collection.hovered_gallery_item = Some(ix);
                        } else if this.collection.hovered_gallery_item == Some(ix) {
                            this.collection.hovered_gallery_item = None;
                        }
                    }
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_mouse_down(ix, ev, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_right_click(ix, ev.position, window, cx);
                }),
            )
    }

    // ---------- 窗口根层弹层（绝不被窄栏 overflow_hidden 裁切） ----------
}

#[cfg(test)]
mod tests {
    use super::tile_size_badge_visible;

    #[test]
    fn tile_size_badge_only_shows_on_real_hover_for_media_tiles() {
        assert!(tile_size_badge_visible(true, false));
        assert!(!tile_size_badge_visible(false, false));
        assert!(!tile_size_badge_visible(true, true));
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/list_view_tests.rs"]
mod list_view_tests;
