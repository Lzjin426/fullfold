//! Content rows.

use super::*;
use crate::masonry::owner_band;
use crate::palette::RADIUS_BUTTON;

impl AppView {
    pub fn render_row_range(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mode = self.navigation.view_mode;
        let cols = self.collection.cols.max(1);
        let gap = GRID_GAP;
        let avail = self.collection.avail_w;
        let total_rows = self.collection.rows.len();
        // 虚拟列表给的 range.start 就是首个可见带；跨桶卡片只在这个带里渲染一次。
        let first_visible_band = range.start;
        let row_tile_h = self.collection.tile_w;
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());

        if self.space == AppSpace::Clips {
            for row_ix in range {
                if row_ix == 0 || row_ix + 1 >= total_rows {
                    out.push(div().size_full().into_any_element());
                    continue;
                }
                let ix = row_ix - 1;
                let Some(item) = self.collection.items.get(ix).cloned() else {
                    out.push(div().into_any_element());
                    continue;
                };
                out.push(self.clip_feed_card(ix, item, window, cx).into_any_element());
            }
            return out;
        }

        for row_ix in range {
            match mode {
                ViewMode::List => {
                    if row_ix == 0 {
                        if list_header_visible(self.collection.items.len(), mode, self.space) {
                            out.push(self.list_header().into_any_element());
                        } else {
                            out.push(div().size_full().into_any_element());
                        }
                        continue;
                    }
                    if row_ix + 1 >= total_rows {
                        out.push(div().size_full().into_any_element());
                        continue;
                    }
                    let ix = row_ix - 1;
                    let Some(item) = self.collection.items.get(ix).cloned() else {
                        out.push(div().into_any_element());
                        continue;
                    };
                    out.push(self.list_row(ix, item, window, cx).into_any_element());
                }
                ViewMode::Rows => {
                    if row_ix == 0 || row_ix + 1 >= total_rows {
                        out.push(div().size_full().into_any_element());
                        continue;
                    }
                    let data_row = row_ix - 1;
                    let start = data_row * cols;
                    if start >= self.collection.items.len() {
                        out.push(div().into_any_element());
                        continue;
                    }
                    let end = (start + cols).min(self.collection.items.len());
                    let mut row = h_flex()
                        .w(px(avail))
                        .gap(px(gap))
                        .items_start()
                        .h(px(row_tile_h + gap));
                    for ix in start..end {
                        let item = self.collection.items[ix].clone();
                        // 固定外槽位：离场缩放只在槽内收，不会挤压/重叠右侧卡片。
                        row = row.child(
                            div()
                                .w(px(self.collection.tile_w))
                                .h(px(row_tile_h))
                                .flex_shrink_0()
                                .child(self.tile(ix, &item, row_tile_h, window, cx)),
                        );
                    }
                    out.push(row.into_any_element());
                }
                ViewMode::Waterfall => {
                    let band_y = row_ix as f32 * MASONRY_BAND;
                    let band_h = self
                        .collection
                        .rows
                        .get(row_ix)
                        .map(|s| s.height.as_f32())
                        .unwrap_or(MASONRY_BAND);
                    let mut band = div().relative().w(px(avail)).h(px(band_h));
                    let bucket = self
                        .collection
                        .mason_bands
                        .get(row_ix)
                        .cloned()
                        .unwrap_or_default();
                    for c in bucket {
                        // 候选来自相交带；只有归属当前带的那一份才绘制，确保跨桶卡片
                        // 在原带被裁掉后仍由首可见带接住，且绝不重复叠加。
                        if owner_band(c.y, c.h, first_visible_band) != Some(row_ix) {
                            continue;
                        }
                        let Some(item) = self.collection.items.get(c.ix).cloned() else {
                            continue;
                        };
                        band = band.child(
                            div()
                                .absolute()
                                .left(px(c.x))
                                .top(px(c.y - band_y))
                                .child(self.tile(c.ix, &item, c.h, window, cx)),
                        );
                    }
                    out.push(band.into_any_element());
                }
            }
        }
        out
    }

    /// 网页剪藏中栏：Cubox 风格紧凑大封面卡片（全出血大图 + 标题 + 来源时间，严格贴合槽位无多余留白）。
    pub(super) fn clip_feed_card(
        &mut self,
        ix: usize,
        item: ItemSummary,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let id = item.id.clone();
        let key = format!("clipcard:{id}");
        let selected = self.collection.selection.iter().any(|s| s == &id)
            || self
                .clip_reader
                .as_ref()
                .map(|c| c.id == id)
                .unwrap_or(false);
        let hover = self.hover_value(&key);
        let show_thumb = item.has_cover;
        let cover_h = Self::clip_cover_h(self.collection.avail_w);
        let translated_title = self
            .translation
            .titles
            .get(&id)
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let card_h = Self::clip_card_height_with_title(
            &item,
            self.collection.avail_w,
            translated_title.is_some(),
        );
        let thumb = if show_thumb {
            self.thumb_for(&id, 512)
        } else {
            None
        };
        let layer = self.thumb_slot_plan(&id, thumb.as_deref(), cx);
        let presentation = &layer.presentation;
        // 视频卡片四态所需快照：下载中 / 失败 / 已下载，均来自后台消息维护的界面态。
        let is_video = item.kind == ItemKind::Video
            || (item.kind == ItemKind::Article && item.platform.is_some());
        let site = site_name(item.source_url.as_deref()).unwrap_or_else(|| {
            if is_video {
                crate::i18n::t("视频").into()
            } else {
                crate::i18n::t("文章").into()
            }
        });
        let date_short = fmt_clip_card_date(item.added_at);
        let meta_line = format!("{site} · {date_short}");
        let drag_payload = self.make_drag_payload(&id);
        let video_ready = item.video_ready;
        let video_dl = self.video.item_download(&id).map(|(_, dl)| {
            (
                dl.percent(),
                dl.phase,
                dl.cancelling,
                dl.downloaded,
                dl.total,
                dl.speed_bps,
            )
        });
        let video_fail = self.video.item_failure(&id).is_some();
        let cover_bg = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let exit = self
            .presentation
            .card_exit
            .visual(&id, Instant::now())
            .unwrap_or(ExitVisual::NONE);
        let card_w = (self.collection.avail_w * exit.scale).max(1.0);
        let exit_dx = (self.collection.avail_w - card_w) * 0.5;

        // 剪藏卡片幽灵＝0.9× 小卡片（封面 + 两行标题 + 来源·时间），
        // 锚点与图库图片本体幽灵共用 drag_ghost_geometry。
        let drag_thumb = thumb.clone();
        let ghost_cache = self.library.image_cache.clone();
        let ghost_body_bg = p.raised;
        let ghost_border = p.card_border;
        let ghost_text = p.text;
        let ghost_muted = p.text_tertiary;
        let ghost_badge = p.badge;
        let ghost_shadow = hsla(0., 0., 0., if p.is_dark { 0.34 } else { 0.14 });
        let ghost_src_w = self.collection.avail_w;
        let ghost_src_h = card_h;
        let ghost_cover_h = cover_h;
        let ghost_title = item.title.clone();
        let ghost_meta = meta_line.clone();

        let card_bg = if selected {
            p.accent_soft
        } else if hover > 0.001 {
            mix(p.raised, p.hover, hover * 0.45)
        } else {
            p.raised
        };
        let card_border = if selected { p.accent } else { p.card_border };

        let rendered_h = (card_h * exit.scale).max(1.0);
        let mut card = v_flex()
            .id(key.clone())
            .w(px(card_w))
            .h(px(rendered_h))
            .relative()
            .left(px(exit_dx))
            .top(px(exit.shift_y))
            .opacity(exit.opacity)
            .rounded(px(RADIUS_BUTTON))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .when(!selected, |d| d.shadow(card_shadow(p.is_dark)))
            .overflow_hidden()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key, if *h { 1. } else { 0. });
                cx.notify();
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
            .on_drag(drag_payload, move |drag, _offset, _, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(ghost_src_w, ghost_src_h);
                let cover_frac = crate::card_ghost_cover_frac(
                    show_thumb,
                    drag_thumb.is_some(),
                    ghost_cover_h,
                    ghost_src_h,
                );
                let ghost = crate::DragCardGhost {
                    w,
                    h,
                    pad_x,
                    pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    cover_frac,
                    thumb: drag_thumb.clone(),
                    body_bg: ghost_body_bg,
                    border: ghost_border,
                    text: ghost_text,
                    muted: ghost_muted,
                    badge: ghost_badge,
                    shadow: ghost_shadow,
                    title: ghost_title.clone(),
                    meta: ghost_meta.clone(),
                    count: drag.ids.len(),
                    image_cache: ghost_cache.clone(),
                };
                cx.new(move |_| ghost)
            });

        if show_thumb || is_video {
            let mut cover = div()
                .w_full()
                .h(px(cover_h))
                .flex_shrink_0()
                .relative()
                // 位图真就绪才撤占位底色；冷路径/失败保留稳定底色，绝不漏空洞。
                .when(layer.show_backdrop, |d| d.bg(cover_bg))
                .rounded_t(px(inner_border_radius(RADIUS_BUTTON, 1.0)))
                .overflow_hidden()
                .child(crate::ui::shared::tile_rects::tile_rect_probe(
                    &self.navigation.tile_rects,
                    format!("g:{id}"),
                ));
            if let Some(path) = thumb
                .as_ref()
                .filter(|_| presentation.current_image.is_none() && presentation.fallback_image.is_none())
            {
                cover = cover.child(
                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded_t(px(inner_border_radius(RADIUS_BUTTON, 1.0)))
                        .object_fit(ObjectFit::Cover)
                        .absolute()
                        .inset_0(),
                );
            } else {
                cover = cover.children(crate::ui::thumb_layers::layered_thumb(
                    thumb.as_deref(),
                    presentation,
                    &self.library.image_cache,
                    inner_border_radius(RADIUS_BUTTON, 1.0),
                    true,
                    ObjectFit::Cover,
                ));
            }
            if thumb.is_none() && is_video {
                cover = cover.child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Video, 22., hsla(0., 0., 1., 0.55))),
                );
            }

            if is_video {
                // 下载进度线：紧贴封面底边，不挤压布局。
                if let Some((Some(percent), _, _, _, _, _)) = video_dl {
                    cover = cover.child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .h(px(2.))
                            .w(relative(percent as f32 / 100.0))
                            .bg(p.accent),
                    );
                }

                let badge_base = || {
                    crate::ui::shared::pill::image_badge()
                        .right(px(8.)).bottom(px(8.)).h(px(22.)).min_w(px(22.))
                        .justify_center()
                        .gap(px(4.))
                };
                // 最新稿时长角标：播放三角 + 两位分/秒（如 01:24）。
                let duration_label = (item.duration_ms > 0).then(|| {
                    let seconds = item.duration_ms / 1000;
                    format!("{:02}:{:02}", seconds / 60, seconds % 60)
                });
                let stop_down = cx.listener(|_, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                });
                let badge =
                    if let Some((_, phase, cancelling, downloaded, total, speed_bps)) = video_dl {
                        // 下载中：百分比胶囊，点击取消（不打开卡片）。
                        let label = crate::video_intake::video_download_status_text(
                            phase, cancelling, downloaded, total, speed_bps,
                        );
                        let cancel_id = id.clone();
                        badge_base()
                            .id("clipvid:cancel")
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, stop_down)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.cancel_video_download(&cancel_id, cx);
                            }))
                            .text_size(px(10.))
                            .text_color(hsla(0., 0., 1., 0.94))
                            .child(label)
                    } else if video_fail {
                        // 失败：重试入口直接在卡片上。
                        let retry_id = id.clone();
                        badge_base()
                            .id("clipvid:retry")
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, stop_down)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.start_video_download(retry_id.clone(), cx);
                            }))
                            .child(icon_el(IconName::RefreshCw, 12., hsla(0., 0., 1., 0.94)))
                    } else if let Some(label) = duration_label {
                        // 时长角标：播放三角 + mm:ss（未下载时点击仍保留下载入口）。
                        let badge = badge_base()
                            .px(px(6.))
                            .gap(px(4.))
                            .child(icon_el(IconName::Play, 9.5, hsla(0., 0., 1., 0.96)))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(0., 0., 1., 0.96))
                                    .child(label),
                            );
                        if video_ready {
                            badge.id("clipvid:ready")
                        } else {
                            let dl_id = id.clone();
                            badge
                                .id("clipvid:download")
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, stop_down)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.start_video_download(dl_id.clone(), cx);
                                }))
                        }
                    } else if video_ready {
                        // 已下载但暂无时长：播放标识；点卡片本身即进入阅读区播放。
                        badge_base().id("clipvid:ready").child(icon_el(
                            IconName::Play,
                            11.,
                            hsla(0., 0., 1., 0.94),
                        ))
                    } else {
                        // 未下载且暂无时长：手动下载入口。
                        let dl_id = id.clone();
                        badge_base()
                            .id("clipvid:download")
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, stop_down)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.start_video_download(dl_id.clone(), cx);
                            }))
                            .child(icon_el(IconName::Download, 12., hsla(0., 0., 1., 0.94)))
                    };
                cover = cover.child(badge);
            }

            card = card.child(cover);
        }

        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .px(px(11.))
            .py(px(if show_thumb || is_video { metrics::SPACE_6 } else { metrics::SPACE_4 }))
            .justify_between()
            .gap(px(if show_thumb || is_video { 3. } else { metrics::SPACE_4 }));

        let mut top_text = v_flex().min_h(px(0.)).overflow_hidden().gap(px(metrics::SPACE_2));

        // 标题行
        top_text = top_text.child(
            div()
                .w_full()
                .text_size(px(metrics::TEXT_BODY))
                .flex_shrink_0()
                .line_height(relative(metrics::LH_TITLE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .line_clamp(2)
                .child(item.title.clone()),
        );
        if let Some(tr) = translated_title {
            top_text = top_text.child(
                div()
                    .w_full()
                    .text_size(px(11.5))
                    .line_height(relative(1.3))
                    .text_color(p.text_secondary)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(tr),
            );
        }

        // 按实际卡高扣除译题增量。退出动画缩小时先减整行，不裁半行。
        if !show_thumb && !is_video && let Some(ex) = Self::clip_excerpt(&item) {
            let extra = card_h - Self::clip_card_base_height(&item, self.collection.avail_w);
            let lines = Self::fitting_excerpt_lines(card_w, rendered_h - extra);
            if lines > 0 {
                let excerpt = div()
                    .w_full()
                    .h(px(Self::EXCERPT_LINE_H * lines as f32))
                    .flex_shrink_0()
                    .text_size(px(metrics::TEXT_BADGE))
                    .line_height(px(Self::EXCERPT_LINE_H))
                    .text_color(p.text_secondary)
                    .child(ex.split_whitespace().collect::<Vec<_>>().join(" "));
                top_text = top_text.child(if lines == 1 {
                    excerpt.truncate()
                } else {
                    excerpt.line_clamp(lines)
                });
            }
        }

        body = body.child(top_text);

        // 底行：来源图标 · 站点 · 月/日 + 高亮数徽标；视频卡统一用圆形播放图标。
        let site_row = site_row_icon(item.site_icon.as_deref());
        let source_icon: AnyElement = if is_video {
            icon_el(IconName::CirclePlay, 11., p.text_tertiary).into_any_element()
        } else {
            site_row_icon_el(site_row, &p)
        };
        body = body.child(
            h_flex()
                .line_height(relative(metrics::LH_CAPTION))
                .flex_shrink_0()
                .gap(px(6.))
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .gap(px(4.))
                        .items_center()
                        .min_w(px(0.))
                        .flex_1()
                        .child(source_icon)
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_BADGE))
                                .text_color(p.text_secondary)
                                .min_w(px(0.))
                                .truncate()
                                .child(site),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(metrics::TEXT_BADGE))
                                .text_color(p.text_secondary)
                                .child(format!("· {date_short}")),
                        ),
                )
                .when(item.highlight_count > 0, |d| {
                    let ink =
                        crate::ui::reader_pane::annotations::palette::line("yellow", p.is_dark);
                    d.child(
                        h_flex()
                            .gap(px(metrics::SPACE_4))
                            .items_center()
                            .flex_shrink_0()
                            .child(icon_el(IconName::Highlighter, metrics::ICON_INLINE, ink))
                            .child(
                                div()
                                    .text_size(px(metrics::TEXT_BADGE))
                                    .text_color(ink)
                                    .child(item.highlight_count.to_string()),
                            ),
                    )
                }),
        );

        card = card.child(body);
        #[cfg(feature = "devtools")]
        if ix == 0 {
            card = card.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.clip_card_first.clone(),
            ));
        }
        #[cfg(feature = "devtools")]
        if selected {
            card = card.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.clip_card_selected.clone(),
            ));
        }
        div().w_full().pb(px(CLIP_CARD_GAP)).child(card)
    }

    /// 卡片封面透明度：已命中缓存缩略图或刚从空间快照恢复的列表直接满不透明，
    /// 跳过 0→1 淡入，避免恢复帧整屏闪入；只有真正新出现且尚无缩略图的条目才淡入。
    pub(super) fn card_fade(&mut self, id: &str, thumb_ready: bool) -> f32 {
        let restored = self.presentation.is_restored_list(&self.collection.items);
        self.presentation.card_fade(id, thumb_ready, restored)
    }

    pub(super) fn make_drag_payload(&self, id: &str) -> DragItems {
        if self.collection.selection.len() > 1 && self.collection.selection.iter().any(|s| s == id)
        {
            DragItems {
                ids: self.collection.selection.clone(),
            }
        } else {
            DragItems {
                ids: vec![id.to_string()],
            }
        }
    }
}
