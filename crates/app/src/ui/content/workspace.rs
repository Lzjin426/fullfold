//! Content workspace.

use super::*;

impl AppView {
    /// 底部浮岛：视图模式（瀑布流/行/列表）+ 密度缩放；
    /// 当图库处于多选（无论右栏是否展开）时，切换为紧凑批量操作胶囊（复制 / 编辑标签 / 导出 / 删除 / 取消；
    /// 回收站为恢复 / 彻底删除 / 取消）。
    pub(crate) fn render_view_dock(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let is_trash = self.navigation.nav == NavSel::Trash;
        let show_batch_dock = self.batch_dock_visible();
        if show_batch_dock {
            let count = self.collection.selection.len();
            let ids_all = self.collection.selection.clone();
            let make_btn = |key: &'static str, icon: IconName, label: &'static str, danger: bool, hover: f32| {
                let fg = if danger { p.danger } else { mix(p.text_secondary, p.text, hover) };
                h_flex()
                    .id(key)
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(5.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(alpha_mul(if danger { alpha_mul(p.danger, 0.14) } else { p.hover }, hover))
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(icon, metrics::ICON_ROW, fg))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(label),
                    )
            };
            let cancel_h = self.hover_value("dock:batch:cancel");
            let mut pill = h_flex()
                .h(px(36.))
                .px(px(3.))
                .gap(px(3.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .occlude()
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .items_center()
                .shadow(pill_shadow(p.is_dark))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .px(px(8.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .whitespace_nowrap()
                        .child(crate::i18n::tf("已选 {} 项", &[("0", format!("{count}"))])),
                )
                .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(p.divider));
            if is_trash {
                let (res_h, purge_h) = (self.hover_value("dock:batch:restore"), self.hover_value("dock:batch:purge"));
                let (ids_res, ids_purge) = (ids_all.clone(), ids_all);
                pill = pill
                    .child(
                        make_btn("dock:batch:restore", IconName::RotateCcw, crate::i18n::t("恢复"), false, res_h)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| { this.set_hover_target("dock:batch:restore", if *h { 1. } else { 0. }); cx.notify(); }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| { this.restore_items(ids_res.clone(), cx); })),
                    )
                    .child(
                        make_btn("dock:batch:purge", IconName::Trash, crate::i18n::t("彻底删除"), true, purge_h)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| { this.set_hover_target("dock:batch:purge", if *h { 1. } else { 0. }); cx.notify(); }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| { this.open_confirm_purge_dialog(ids_purge.clone(), cx); })),
                    );
            } else if self.collection.content_w < 560. {
                let key = "dock:batch:more";
                pill = pill.child(make_btn("dock:batch:exp", IconName::Download, crate::i18n::t("导出"), false, self.hover_value("dock:batch:exp"))
                    .relative().child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "dock:batch:exp".into()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(r) = this.navigation.tile_rects.get_visible("dock:batch:exp", this.viewport_w, this.viewport_h) {
                            this.open_image_export_popover(ids_all.clone(), (r.x, r.y), Some("dock:batch:exp"), cx);
                        }
                    })))
                    .child(self.pill_inner_btn(key, IconName::Ellipsis, false, true, false)
                        .relative().child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, key.into()))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_toolbar_menu(crate::ContextMenuKind::BatchMore, cx);
                        })));
            } else {
                let (copy_h, tag_h) = (self.hover_value("dock:batch:copy"), self.hover_value("dock:batch:tag"));
                let (exp_h, del_h) = (self.hover_value("dock:batch:exp"), self.hover_value("dock:batch:del"));
                let (ids_copy, ids_exp, ids_del) = (ids_all.clone(), ids_all.clone(), ids_all);
                pill = pill
                    .child(
                        make_btn("dock:batch:copy", IconName::Copy, crate::i18n::t("复制"), false, copy_h)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| { this.set_hover_target("dock:batch:copy", if *h { 1. } else { 0. }); cx.notify(); }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                                if !crate::state::external_search::selection_has_external_ids(&ids_copy) {
                                    this.bg.send(Job::CopyItems(ids_copy.clone()));
                                }
                            })),
                    )
                    .child(
                        make_btn("dock:batch:tag", IconName::Tag, crate::i18n::t("编辑标签"), false, tag_h).relative().child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "dock:batch:tag".into()))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| { this.set_hover_target("dock:batch:tag", if *h { 1. } else { 0. }); cx.notify(); }))
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                let pos = ev.position();
                                this.open_tag_popover(true, false, Some("dock:batch:tag"), (pos.x.into(), pos.y.into()), window, cx);
                            })),
                    )
                    .child(
                        make_btn("dock:batch:exp", IconName::Download, crate::i18n::t("导出"), false, exp_h)
                            .relative()
                            .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "dock:batch:exp".into()))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| { this.set_hover_target("dock:batch:exp", if *h { 1. } else { 0. }); cx.notify(); }))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                let pos = ev.position();
                                this.open_image_export_popover(ids_exp.clone(), (pos.x.into(), pos.y.into()), Some("dock:batch:exp"), cx);
                            })),
                    )
                    .child(
                        make_btn("dock:batch:del", IconName::Trash, crate::i18n::t("移入回收站"), true, del_h)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| { this.set_hover_target("dock:batch:del", if *h { 1. } else { 0. }); cx.notify(); }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| { this.request_trash(ids_del.clone(), cx); })),
                    );
            }
            return h_flex()
                .absolute()
                .bottom(px(16.))
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    pill.child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(p.divider))
                        .child(
                            div()
                                .id("dock:batch:cancel")
                                .h(px(28.))
                                .px(px(8.))
                                .rounded(px(crate::palette::RADIUS_PILL))
                                .bg(alpha_mul(p.hover, cancel_h))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(mix(p.text_secondary, p.text, cancel_h))
                                .child(crate::i18n::t("取消"))
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("dock:batch:cancel", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.collection.selection.clear();
                                    this.collection.anchor_ix = None;
                                    this.load_selection();
                                    this.grid_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        ),
                );
        }
        // 底部浮岛：图库与 Quiet 仓库视图共用（剪藏模式不展示）。
        {
            const DOCK_W: f32 = 5. * metrics::TOOLBAR_PILL_BTN_W + 24.;
            let dock_left = ((self.collection.content_w - DOCK_W) * 0.5).max(16.0);
            let mut vp = h_flex()
                .absolute()
                .bottom(px(16.))
                .left(px(dock_left))
                .w(px(DOCK_W))
                .h(px(metrics::TOOLBAR_PILL_H))
                .px(px(metrics::TOOLBAR_PILL_PAD))
                .gap(px(metrics::TOOLBAR_PILL_GAP))
                .rounded(px(crate::palette::RADIUS_PILL))
                // 浮岛悬在内容之上：整块拦截鼠标，避免点击穿透到下方卡片。
                .occlude()
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .items_center()
                .justify_center()
                .shadow(pill_shadow(p.is_dark));

            for (mode, icon, key, label) in [
                (ViewMode::Waterfall, IconName::LayoutDashboard, "fg:view:waterfall", crate::i18n::t("瀑布流")),
                (ViewMode::Rows, IconName::Grid2x2, "fg:view:rows", crate::i18n::t("方格")),
                (ViewMode::List, IconName::List, "fg:view:list", crate::i18n::t("列表")),
            ] {
                #[cfg(feature = "devtools")]
                let probe = match key {
                    "fg:view:waterfall" => Some(self.devtools_hub.rects.dock_view_waterfall.clone()),
                    "fg:view:rows" => Some(self.devtools_hub.rects.dock_view_rows.clone()),
                    _ => Some(self.devtools_hub.rects.dock_view_list.clone()),
                };
                let active = self.navigation.view_mode == mode;
                let hover = self.hover_value(key);
                let bg = if active {
                    p.active
                } else if hover > 0.001 {
                    alpha_mul(p.hover, hover)
                } else {
                    transparent()
                };
                let fg = if active { p.text } else { p.text_secondary };
                let mut btn = div()
                    .relative()
                    .id(key)
                    .w(px(metrics::TOOLBAR_PILL_BTN_W))
                    .h(px(metrics::TOOLBAR_PILL_BTN_H))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(icon, metrics::ICON_TOOLBAR, fg))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        if *h {
                            this.tip_enter("view-dock", key);
                        } else {
                            this.tip_leave("view-dock", key);
                        }
                        cx.notify();
                    }))
                    .when(cfg!(feature = "devtools"), |d| {
                        #[cfg(feature = "devtools")]
                        {
                            if let Some(slot) = probe.clone() {
                                return d.child(crate::devtools::rect_probe(slot));
                            }
                        }
                        d
                    })
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.tip_press("view-dock", key);
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if this.navigation.view_mode != mode {
                            this.navigation.view_mode = mode;
                            this.restart_view_fade();
                            this.collection.reset_scroll_pending = true;
                            this.collection.layout_sig = (255, 0, 0, 0, false);
                            this.save_preferences();
                            if this.quiet_gallery_active() {
                                this.quiet.epoch += 1;
                                this.quiet.scroll.set_offset(point(px(0.), px(0.)));
                            }
                            #[cfg(feature = "devtools")]
                            {
                                this.dev_dirty = true;
                            }
                            this.grid_focus.focus(window, cx);
                        }
                        cx.notify();
                    }));
                btn = with_icon_tip(
                    btn,
                    &p,
                    self.active_tip(),
                    key,
                    TipPlacement::AboveLeft,
                    label,
                    None,
                );
                vp = vp.child(btn);
            }

            // 细竖分隔线 + 缩略图密度缩放（- / +）
            let zoom_out_h = self.hover_value("fg:zoom:out");
            let zoom_in_h = self.hover_value("fg:zoom:in");
            let can_zoom_out = self.navigation.tile_scale > 145.0 && self.navigation.view_mode != ViewMode::List;
            let can_zoom_in = self.navigation.tile_scale < 355.0 && self.navigation.view_mode != ViewMode::List;
            let zoom_out = div()
                .relative()
                .id("fg:zoom:out")
                .when(cfg!(feature = "devtools"), |d| {
                    #[cfg(feature = "devtools")]
                    {
                        return d.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.dock_zoom_out.clone(),
                        ));
                    }
                    #[allow(unreachable_code)]
                    d
                })
                .w(px(24.))
                .h(px(24.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(if can_zoom_out {
                    alpha_mul(p.hover, zoom_out_h)
                } else {
                    transparent()
                })
                .flex()
                .items_center()
                .justify_center()
                .when(can_zoom_out, |d| d.cursor_pointer())
                .text_size(px(metrics::ICON_TOOLBAR))
                .text_color(if can_zoom_out {
                    p.text_secondary
                } else {
                    alpha_mul(p.text_tertiary, 0.4)
                })
                .child(icon_el(IconName::Minus, metrics::ICON_TOOLBAR, if can_zoom_out { p.text_secondary } else { alpha_mul(p.text_tertiary, 0.4) }))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("fg:zoom:out", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("view-dock", "fg:zoom:out");
                    } else {
                        this.tip_leave("view-dock", "fg:zoom:out");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("view-dock", "fg:zoom:out");
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if can_zoom_out {
                        this.adjust_tile_scale(-28.0);
                        if this.quiet_gallery_active() {
                            this.quiet.epoch += 1;
                        }
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }
                }));
            let zoom_out = with_icon_tip(
                zoom_out,
                &p,
                self.active_tip(),
                "fg:zoom:out",
                TipPlacement::AboveLeft,
                crate::i18n::t("缩小缩略图"),
                None,
            );
            let zoom_in = div()
                .relative()
                .id("fg:zoom:in")
                .when(cfg!(feature = "devtools"), |d| {
                    #[cfg(feature = "devtools")]
                    {
                        return d.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.dock_zoom_in.clone(),
                        ));
                    }
                    #[allow(unreachable_code)]
                    d
                })
                .w(px(24.))
                .h(px(24.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(if can_zoom_in {
                    alpha_mul(p.hover, zoom_in_h)
                } else {
                    transparent()
                })
                .flex()
                .items_center()
                .justify_center()
                .when(can_zoom_in, |d| d.cursor_pointer())
                .text_size(px(metrics::ICON_TOOLBAR))
                .text_color(if can_zoom_in {
                    p.text_secondary
                } else {
                    alpha_mul(p.text_tertiary, 0.4)
                })
                .child(icon_el(IconName::Plus, metrics::ICON_TOOLBAR, if can_zoom_in { p.text_secondary } else { alpha_mul(p.text_tertiary, 0.4) }))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("fg:zoom:in", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("view-dock", "fg:zoom:in");
                    } else {
                        this.tip_leave("view-dock", "fg:zoom:in");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("view-dock", "fg:zoom:in");
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if can_zoom_in {
                        this.adjust_tile_scale(28.0);
                        if this.quiet_gallery_active() {
                            this.quiet.epoch += 1;
                        }
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }
                }));
            let zoom_in = with_icon_tip(
                zoom_in,
                &p,
                self.active_tip(),
                "fg:zoom:in",
                TipPlacement::AboveLeft,
                crate::i18n::t("放大缩略图"),
                None,
            );
            vp = vp
                .child(div().w(px(1.)).h(px(16.)).mx(px(3.)).bg(p.divider))
                .child(zoom_out)
                .child(zoom_in);

            vp
        }
    }

    pub fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        // Quiet 图库是图像空间里的只读特殊视图，不来自图库条目列表。
        if self.quiet_gallery_active() {
            // Quiet 图片双击进入的详情与主图库共用同一个内嵌详情工作区。
            if !self.apple_display_unverified()
                && self.preview_source() == PreviewSource::Quiet
                && self
                    .modal
                    .overlay
                    .as_ref()
                    .map(|ov| ov.mode == crate::PreviewMode::Detail)
                    .unwrap_or(false)
            {
                return self.render_detail_view(window, cx);
            }
            return self.render_quiet_gallery(window, cx);
        }
        // 独立的「剪藏配图」侧栏入口已撤除；旧状态若仍残留则回落到当前图库导航视图。
        if self.clip_images.active {
            self.leave_clip_images_view();
        }
        // 图库详情只替换中间工作区；左侧栏/右侧检查器由根层保持原样。
        if self.space == AppSpace::Gallery
            && self
                .modal.overlay
                .as_ref()
                .map(|ov| ov.mode == crate::PreviewMode::Detail)
                .unwrap_or(false)
        {
            return self.render_detail_view(window, cx);
        }
        let toolbar = self.render_toolbar(window, cx);
        // 列表外跳转目标在列表布局/查询都就绪后一次性滚入视口；普通列表内选择不会走到这里。
        self.sync_pending_clip_reveal();

        let this = cx.entity();
        let probe_view = this.clone();
        let rows = self.collection.rows.clone();
        let is_clips = self.space == AppSpace::Clips;
        let mode_tag = if is_clips {
            "clips"
        } else {
            match self.navigation.view_mode {
                ViewMode::Waterfall => "w",
                ViewMode::Rows => "r",
                ViewMode::List => "l",
            }
        };
        let grid_id = format!("grid-{mode_tag}-{}", self.collection.cols);
        let list_handle = self.collection.list_handle.clone();
        let grid = v_virtual_list(this, grid_id, rows, move |app, range, window, cx| {
            let mut elements = app.render_row_range(range.clone(), window, cx);
            if !range.is_empty() && !elements.is_empty() {
                let first = elements.remove(0);
                let probe = crate::ui::visible_range_probe::VisibleRangeProbe::new(
                    probe_view.clone(), range, first,
                );
                elements.insert(0, probe.into_any_element());
            }
            elements
        })
        .track_scroll(&list_handle)
        .size_full();

        let fade = self.presentation.view_fade.value(Instant::now()).clamp(0.0, 1.0);
        let empty = self.collection.items.is_empty() && !self.external_search.pending;

        let mut area = if is_clips {
            let w = if self.clip_focus_mode {
                0.0
            } else {
                self.collection.content_w
            };
            v_flex()
                .relative()
                .w(px(w))
                .flex_shrink_0()
                .min_h(px(0.))
                .h_full()
                .bg(p.sidebar)
                .when(w > 1.0, |d| d.border_r_1().border_color(p.divider))
                .overflow_hidden()
        } else {
            v_flex()
                .relative()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .h_full()
                .bg(p.canvas)
                .overflow_hidden()
        };
        if is_clips && self.clip_focus_mode {
            return area;
        }

        // 键盘焦点提示只走绝对定位覆盖层（零布局占位），且仅在键盘模态显示：
        // 不能把 border_1 写进 focus 样式，否则鼠标点空白自动聚焦时 1px 边框会挤动卡片宽度、
        // 换行与虚拟列表滚动位置，整列左右还会出现蓝线。
        let show_collection_focus = collection_focus_ring_visible(
            self.collection_focus.is_focused(window),
            window.last_input_was_keyboard(),
        );
        // 统一在容器层承接空白区按下：框选锚点 + 取消选中 + 失焦搜索条（保留结果）+ 关闭右键菜单。
        // 拖拽超过阈值后由 `on_grid_drag_move` 接管，实时框选经过的卡片。
        let grid_area = div()
            .id("gallery-grid-area")
            .track_focus(&self.collection_focus)
            .relative()
            .flex_1()
            .min_h(px(0.))
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                // 用户手动滚动立刻放弃尚未落地的外部跳转定位，不在后续帧拉回。
                if this.collection.pending_reveal.is_some() {
                    this.cancel_clip_reveal();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.cancel_clip_reveal();
                    this.navigation.context_menu = None;
                    if this.navigation.search_open {
                        this.dismiss_search_bar(window, cx);
                    }
                    this.grid_focus.focus(window, cx);
                    // 框选只用于图库网格；剪藏流保持原有的「点空白清选区」。
                    let additive =
                        ev.modifiers.control || ev.modifiers.platform || ev.modifiers.shift;
                    this.collection.marquee = None;
                    this.collection.marquee_anchor = (this.space == AppSpace::Gallery)
                        .then(|| {
                            (
                                ev.position,
                                if additive && !this.selection_has_external() {
                                    this.collection.selection.clone()
                                } else {
                                    Vec::new()
                                },
                            )
                        });
                    if !additive && !this.collection.selection.is_empty() {
                        this.collection.selection.clear();
                        this.load_selection();
                        cx.notify();
                    }
                }),
            )
            .on_drag(MarqueeDrag, |_, _, _, cx| cx.new(|_| EmptyDragGhost))
            .on_drag_move::<MarqueeDrag>(cx.listener(
                |this, ev: &DragMoveEvent<MarqueeDrag>, _, cx| {
                    this.on_grid_drag_move(ev, cx);
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_marquee(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_marquee(cx)),
            )
            .on_mouse_move(
                cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    // 在窗口外松开等收不到 mouse_up 的情况下，靠下一次悬停移动收尾。
                    if this.collection.marquee_anchor.is_some()
                        && ev.pressed_button != Some(MouseButton::Left)
                    {
                        this.finish_marquee(cx);
                    }
                }),
            )
            .child(grid)
            .child(Scrollbar::vertical(&self.collection.list_handle).viewport_from_layout());
        let grid_area = {
            let mut area = grid_area;
            if let Some(m) = self.collection.marquee.as_ref().filter(|m| m.active) {
                let x0 = m.start.x.min(m.current.x) - m.bounds.origin.x;
                let y0 = m.start.y.min(m.current.y) - m.bounds.origin.y;
                let w = (m.start.x.max(m.current.x) - m.start.x.min(m.current.x)).max(px(1.));
                let h = (m.start.y.max(m.current.y) - m.start.y.min(m.current.y)).max(px(1.));
                area = area.child(
                    div()
                        .absolute()
                        .left(x0)
                        .top(y0)
                        .w(w)
                        .h(h)
                        .rounded(px(4.))
                        .bg(alpha_mul(p.accent, 0.10))
                        .border_1()
                        .border_color(alpha_mul(p.accent, 0.85)),
                );
            }
            if show_collection_focus {
                area = area.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(p.accent),
                );
            }
            area
        };

        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };
        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .px(px(pad_x))
            .opacity(fade)
            .child(grid_area);

        let now = Instant::now();
        let show_skeleton =
            empty && self.presentation.loading.is_visible(now) && self.presentation.load_error.is_none() && self.lib.is_some();
        let awaiting = empty && self.presentation.loading.is_pending() && self.presentation.load_error.is_none();
        let welcome_blocks_empty =
            self.lib.is_none() || self.welcome.as_ref().is_some_and(|w| !w.can_cancel);
        // 剪藏空库：主区居中给出「连接浏览器插件」引导（场景 58），中栏列表留白不重复出卡。
        let clips_first_run = is_clips
            && self.collection.counts.all == 0
            && self.collection.counts.archived == 0
            && self.collection.counts.trashed == 0
            && self.navigation.search_text.trim().is_empty()
            && self.navigation.conds.count() == 0;
        if show_skeleton {
            body = body.child(self.render_skeleton(now, cx.reduce_motion() || !crate::motion::ui_motion_enabled()));
        } else if empty && !awaiting && !welcome_blocks_empty && !clips_first_run {
            body = body.child(self.render_empty_state(cx));
        }

        // 中栏叠加层按 `content_layer_order` 的绘制顺序拼装：顶栏必须晚于回收站
        // 横幅 / 已选条件条绘制，长在按钮内部、向下伸出顶栏带的悬停气泡才不会被
        // 下方横幅压住下半截。
        let mut body = Some(body);
        let mut top_banner = self.render_top_banner(cx);
        let mut toolbar = Some(toolbar);
        let mut import_line = self.interaction.import.as_ref().map(|im| {
            let frac = im.progress.clamp(0.0, 1.0);
            let width = (self.collection.content_w.max(60.0)) * frac;
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(2.5))
                .bg(p.subtle)
                .child(div().h_full().bg(p.accent).w(px(width)))
        });
        let mut view_dock = (!is_clips).then(|| self.render_view_dock(cx));

        // 搜索输入栏：
        // - 剪藏窄栏模式：整齐停靠在顶栏下方，单层无套娃，绝不挡顶栏按钮；
        // - 图库宽画廊模式：顶部居中悬浮轻胶囊，边看结果边直接点图。
        let mut search_bar = if self.navigation.search_open {
            let close_hover = self.hover_value("search:close");
            let has_text = !self.navigation.search_text.trim().is_empty();
            let search_inner = h_flex()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .items_center()
                .child(Input::new(&self.navigation.search).appearance(false));
            let close_btn = div()
                .id("search:close")
                .w(px(22.))
                .h(px(22.))
                .rounded(px(11.))
                .bg(alpha_mul(p.hover, close_hover))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_pointer()
                .child(icon_el(IconName::X, 13., p.text_secondary))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("search:close", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if has_text {
                        this.clear_search(window, cx);
                    } else {
                        this.dismiss_search_bar(window, cx);
                    }
                }));

            Some(if is_clips {
                h_flex()
                    .absolute()
                    .top(px(52.))
                    .left(px(CLIP_PAD_X))
                    .right(px(CLIP_PAD_X))
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(9.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.accent)
                    .items_center()
                    .shadow(pill_shadow(p.is_dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(icon_el(IconName::Search, 14., p.accent))
                    .child(search_inner)
                    .child(close_btn)
            } else {
                let search_w = 420.0f32.min((self.collection.content_w - 32.0).max(240.0));
                let search_left = ((self.collection.content_w - search_w) * 0.5).max(16.0);
                h_flex()
                    .absolute()
                    .top(px(10.))
                    .left(px(search_left))
                    .w(px(search_w))
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(8.))
                    .rounded(px(18.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.accent)
                    .items_center()
                    .shadow(popup_shadow(p.is_dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(icon_el(IconName::Search, 15., p.accent))
                    .child(search_inner)
                    .child(close_btn)
            })
        } else {
            None
        };

        for layer in content_layer_order(is_clips, self.navigation.search_open) {
            match layer {
                ContentLayer::Body => area = area.children(body.take()),
                ContentLayer::TopBanner => area = area.children(top_banner.take()),
                ContentLayer::SearchBar => area = area.children(search_bar.take()),
                ContentLayer::Toolbar => area = area.children(toolbar.take()),
                ContentLayer::ImportProgress => area = area.children(import_line.take()),
                ContentLayer::ViewDock => area = area.children(view_dock.take()),
            }
        }

        area.image_cache(self.library.image_cache.clone())
    }
}

/// 剪藏/图库列表的键盘焦点框只在键盘模态绘制；鼠标点击空白自动聚焦时不显示。
fn collection_focus_ring_visible(focused: bool, keyboard: bool) -> bool {
    focused && keyboard
}

#[cfg(test)]
mod tests {
    use super::collection_focus_ring_visible;

    #[test]
    fn collection_focus_ring_requires_keyboard_modality() {
        assert!(collection_focus_ring_visible(true, true));
        assert!(!collection_focus_ring_visible(true, false));
        assert!(!collection_focus_ring_visible(false, true));
    }
}

impl AppView {
    pub(crate) fn batch_dock_visible(&self) -> bool {
        self.space == AppSpace::Gallery
            && !self.quiet_gallery_active()
            && self.collection.selection.len() > 1
            && !self.selection_has_external()
    }
}
