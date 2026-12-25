//! Main-window rendering and window controls.

use gpui_kit::component::input::{Enter, Escape};
use crate::*;

impl AppView {
    /// Windows 一体化自绘窗口控制：最小化 / 最大化（还原）/ 关闭。
    ///
    /// 命中区使用原生 `WindowControlArea`，保留 Windows 靠边分屏、双击最大化与关闭拦截；
    /// macOS 走系统红绿灯，网页演示版保持 macOS 视觉（侧栏左上角装饰性交通灯），
    /// 两者都不进入此函数。
    #[cfg(not(any(target_os = "macos", target_family = "wasm")))]
    fn render_window_controls(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let maximized = window.is_maximized();
        let close_hover = self.hover_value("win:close");
        let min_hover = self.hover_value("win:min");
        let max_hover = self.hover_value("win:max");

        let mut bar = h_flex()
            .absolute()
            .top_0()
            .right_0()
            .h(px(52.))
            .pr(px(8.))
            .pl(px(4.))
            .gap(px(2.))
            .items_center();

        // 与右侧工具内容之间留一条极细分组线，避免按钮像飘在工具栏里。
        bar = bar.child(div().w(px(1.)).h(px(16.)).mr(px(4.)).bg(p.divider));

        #[allow(unused_mut)]
        let mut min_btn = div()
            .id("win:min")
            .w(px(36.))
            .h(px(28.))
            .rounded(px(7.))
            .bg(alpha_mul(p.hover, min_hover))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_pointer()
            .child(icon_el(IconName::Minus, 14., p.text_secondary))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("win:min", if *h { 1. } else { 0. });
                cx.notify();
            }));
        #[allow(unused_mut)]
        let mut max_btn = div()
            .id("win:max")
            .w(px(36.))
            .h(px(28.))
            .rounded(px(7.))
            .bg(alpha_mul(p.hover, max_hover))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_pointer()
            .child(icon_el(
                if maximized {
                    IconName::Minimize2
                } else {
                    IconName::Maximize2
                },
                13.,
                p.text_secondary,
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("win:max", if *h { 1. } else { 0. });
                cx.notify();
            }));
        #[allow(unused_mut)]
        let mut close_btn = div()
            .id("win:close")
            .w(px(36.))
            .h(px(28.))
            .rounded(px(7.))
            .bg(alpha_mul(p.danger, close_hover * 0.9))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_pointer()
            .child(icon_el(
                IconName::X,
                14.,
                if close_hover > 0.5 {
                    white()
                } else {
                    p.text_secondary
                },
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("win:close", if *h { 1. } else { 0. });
                cx.notify();
            }));

        #[cfg(target_os = "windows")]
        {
            min_btn = min_btn.window_control_area(WindowControlArea::Min);
            max_btn = max_btn.window_control_area(WindowControlArea::Max);
            close_btn = close_btn.window_control_area(WindowControlArea::Close);
        }
        #[cfg(target_os = "linux")]
        {
            min_btn = min_btn.on_click(|_, window, _| window.minimize_window());
            max_btn = max_btn.on_click(|_, window, _| window.zoom_window());
            close_btn = close_btn.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.request_window_close(window, cx);
            }));
        }

        Some(bar.child(min_btn).child(max_btn).child(close_btn))
    }

    /// macOS 走系统红绿灯；网页演示版由侧栏左上角绘制同款装饰性交通灯，
    /// 右上角不显示任何 Windows 窗口按钮。
    #[cfg(any(target_os = "macos", target_family = "wasm"))]
    fn render_window_controls(&self, _window: &Window, _cx: &mut Context<Self>) -> Option<Div> {
        None
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 独立阅读窗：只渲染纯净正文舞台（同一 AppView 阅读器），绝不进入主窗三栏逻辑。
        if self.reader_popout.is_some() {
            return self.render_clip_reader_window(window, cx).into_any_element();
        }
        boot_perf::first_frame();
        let vp = window.viewport_size();
        self.viewport_w = vp.width.as_f32();
        self.viewport_h = vp.height.as_f32();
        crate::animated_images::drain_pending_image_drops(cx, Some(window));
        let background_anim_allowed = self.modal.image_preview.is_none()
            && self.modal.dialog.is_none()
            && self.modal.recapture_queue.is_empty()
            && self.reader.is_none()
            && !matches!(
                self.modal.overlay.as_ref().map(|ov| ov.mode),
                Some(crate::PreviewMode::QuickLook)
            );
        crate::ui::animated_image::set_background_playback_allowed(background_anim_allowed);
        // 递增原位视频帧号：与上一帧 canvas 探针配对判断视频块是否已滚出虚拟列表。
        self.video.paint_gen = self.video.paint_gen.wrapping_add(1);
        self.navigation.tile_rects.begin_frame();
        #[cfg(feature = "devtools")]
        {
            self.dev_scale = window.scale_factor();
        }
        if !self.focused_once {
            self.grid_focus.focus(window, cx);
            self.focused_once = true;
        }
        // 浮层 HEX 输入框关闭后归还主网格焦点：close_popup 没有 window，
        // 用一次性标记在下一帧补上，避免方向键 / 快捷键全部失灵。
        if self.navigation.filter_picker.restore_grid_focus {
            self.navigation.filter_picker.restore_grid_focus = false;
            self.grid_focus.focus(window, cx);
        }
        if self.navigation.context_menu_focus_restore {
            self.navigation.context_menu_focus_restore = false;
            let other_overlay_wants_focus = self.navigation.popup.is_some()
                || self.modal.dialog.is_some()
                || self.navigation.search_panel.is_some()
                || self.navigation.quick_jump.is_some()
                || self.navigation.inspector_popover.is_some()
                || self.navigation.icon_picker.is_some()
                || self.interaction.editing.is_some()
                || self.interaction.tag_picker_open
                || self.interaction.folder_picker_open
                || self.welcome.is_some()
                || self.modal.image_preview.is_some();
            if self.navigation.context_menu.is_none() && !other_overlay_wants_focus {
                self.grid_focus.focus(window, cx);
            }
        }
        self.tick_animations(window, cx);
        self.sync_media_notes_context(cx);
        if let Some((started, bytes)) = boot_perf::article_open_take_ready() {
            // 正文已提交：等含长文的第一帧真正渲染完成（含文本布局）后再落点。
            window.on_next_frame(move |_, _| boot_perf::article_open_emit(started, bytes));
        }
        self.sync_layout();
        // 布局（含切空间首帧偏移恢复）落定后，立刻按当前视口计算可见缩略图保留区，
        // 再进入本帧卡片渲染，避免保护区滞后一帧导致首帧解码挤掉可见项。
        self.sync_gallery_protected_images(cx);
        #[cfg(target_family = "wasm")]
        crate::web_scene::publish_layout_probe(self);

        #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
        if self.controls_gallery.is_some() {
            return self.render_controls_gallery(window, cx).into_any_element();
        }
        let is_clips = self.space == AppSpace::Clips;
        let sidebar = if is_clips && self.clip_focus_mode {
            div().w(px(0.)).h_full().overflow_hidden()
        } else {
            self.render_sidebar(window, cx)
        };
        let content = self.render_content(window, cx);
        let reader_pane = if is_clips {
            Some(self.render_reader_pane(window, cx))
        } else {
            None
        };
        let inspector = self.render_inspector(window, cx);
        let notice_layers = self.render_notice_layers(window, cx);
        // Quiet 风格随文边注 / 窄窗行侧标记：与正文共用画布，不占独立右栏。
        let annotation_margin = if is_clips {
            self.render_annotation_margin(window, cx)
        } else {
            None
        };
        let annotation_peek = if is_clips {
            self.render_annotation_peek(cx)
        } else {
            None
        };
        let annotation_hand = if is_clips {
            self.render_annotation_hand_editor(cx)
        } else {
            None
        };
        let sel_popover = self.render_annotation_toolbar(cx);
        let translate_bubble = if is_clips { self.render_selection_translate(cx) } else { None };
        let root_popup = self.render_root_popup(window, cx);
        let export_over_search = crate::ui::search_panel::search_export_overlay_above_search(
            self.navigation.search_panel.is_some(),
            matches!(
                self.navigation.inspector_popover,
                Some(crate::ui::inspector::popovers::InspectorPopover::ImageExport { .. })
            ),
        );
        let inspector_popover = if export_over_search {
            None
        } else {
            self.render_inspector_popover(window, cx)
        };
        let ctx_menu = self.render_context_menu(window, cx);
        let icon_picker = self.render_icon_picker(window, cx);
        let overlay = self.render_overlay(window, cx);
        let snapshot_image = self.render_image_preview(window, cx);
        let reader = self.render_reader(window, cx);
        let settings_dlg = self.render_settings_modal(window, cx);
        let quiet_dlg = self.render_quiet_export_dialog(window, cx);
        let migration_dlg = self.render_migration_dialog(window, cx);
        let quiet_versions_dlg = self.render_quiet_versions_dialog(window, cx);
        let cloud_history_dlg: Option<Div> = {
            #[cfg(not(target_family = "wasm"))]
            {
                self.render_cloud_history_modal(window, cx)
            }
            #[cfg(target_family = "wasm")]
            {
                None
            }
        };
        let quiet_repo_picker = self.render_quiet_repo_picker(window, cx);
        let obsidian_picker = self.render_obsidian_picker(window, cx);
        let image_pick = self.render_image_pick_sheet(window, cx);
        let dialog = self.render_dialog(window, cx);
        let recapture_dialog = self.render_recapture_dialog(window, cx);
        let video_lightbox = self.render_video_lightbox(window, cx);
        let media_notes_panel = self.render_media_notes_panel(cx);
        let media_notes_editor = self.render_media_notes_editor(cx);
        let video_close_guard = self.render_video_close_guard(cx);
        let video_release_confirm = self.render_video_release_confirm_overlay(cx);
        let exit_draft_guard = self.render_exit_draft_guard(cx);
        let video_orb = self.render_video_download_orb(cx);
        let search_panel = self.render_search_panel(window, cx);
        let quick_jump = self.render_quick_jump(window, cx);
        let export_over_search_layer = if export_over_search {
            self.render_inspector_popover(window, cx)
        } else {
            None
        };
        let welcome = self.render_welcome(window, cx);
        let window_controls = self.render_window_controls(window, cx);
        let drag = self.render_drag_overlay(self.interaction.drag_count);

        // devtools：真实交互（开合检查器 / 切条目 / 清空检查器等）后节流重写状态文件。
        #[cfg(feature = "devtools")]
        if self.dev_dirty {
            self.dev_dirty = false;
            devtools::touch_state(self, cx);
        }

        let show_sidebar_splitter =
            !(is_clips && self.clip_focus_mode) && !self.chrome.sidebar_collapsed;
        let show_feed_splitter = is_clips && !self.clip_focus_mode;
        let drag_active = self.chrome.pane_drag.map(|d| d.kind);

        let make_splitter = |id: &'static str, kind: PaneDragKind, cx: &mut Context<Self>| {
            let p = self.palette;
            let active = drag_active == Some(kind);
            let hover = self.hover_value(id);
            let line_alpha = if active { 0.9 } else { hover * 0.65 };
            let line_bg = if line_alpha > 0.01 {
                crate::palette::alpha_mul(p.accent, line_alpha)
            } else {
                crate::palette::transparent()
            };
            div()
                .id(id)
                .w(px(6.))
                .ml(px(-3.))
                .mr(px(-3.))
                .h_full()
                .flex_shrink_0()
                .cursor(CursorStyle::ResizeLeftRight)
                .flex()
                .justify_center()
                .child(div().w(px(2.)).h_full().bg(line_bg))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(id, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.begin_pane_resize(kind, ev, cx);
                    }),
                )
        };

        let sb_splitter = if show_sidebar_splitter {
            Some(make_splitter("split:sidebar", PaneDragKind::Sidebar, cx))
        } else {
            None
        };
        let feed_splitter = if show_feed_splitter {
            Some(make_splitter("split:feed", PaneDragKind::ClipFeed, cx))
        } else {
            None
        };

        let inspector_splitter = (!self.chrome.inspector_state.collapsed()
            && self.chrome.inspector_spring.value > 1.)
            .then(|| make_splitter("split:inspector", PaneDragKind::Inspector, cx));
        let focus = self.grid_focus.clone();
        let is_fullscreen = window.is_fullscreen();
        let glass_sidebar_w = if is_clips && self.clip_focus_mode
        {
            0.0
        } else {
            self.chrome.sidebar_spring.value.clamp(0.0, 400.0)
        };
        let glass_w = if crate::palette::glass_enabled() {
            glass_sidebar_w
        } else {
            0.0
        };
        self.native_glass
            .sync(glass_w, self.palette.is_dark, is_fullscreen, window);
        self.sync_quicklook_glass(window);
        // 网页演示版画布真透明：侧栏区域直接露出 iframe 外的毛玻璃背板；
        // 桌面端继续走系统原生毛玻璃 / 实色回退。
        #[cfg(target_family = "wasm")]
        let root_bg = crate::palette::transparent();
        #[cfg(not(target_family = "wasm"))]
        let root_bg = crate::palette::glass_window(&self.palette, is_fullscreen);
        let mut root = h_flex()
            .size_full()
            .bg(root_bg)
            .text_color(self.palette.text)
            .text_size(px(13.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if this.apple_any_menu_open() {
                        this.close_apple_menus();
                        cx.notify();
                    }
                    if this.detail_header_menu().is_some() {
                        let focus = this
                            .modal
                            .overlay
                            .as_ref()
                            .and_then(|ov| ov.detail_header_menu_focus.clone());
                        this.close_detail_header_menu();
                        if let Some(focus) = focus {
                            focus.focus(window, cx);
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.update_image_width_drag(ev.position.x.as_f32(), cx) {
                    return;
                }
                this.move_pane_resize(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.finish_image_width_drag(cx) {
                        return;
                    }
                    if this.finish_pane_resize(cx) {
                        return;
                    }
                    if let Some(c) = &mut this.clip_reader {
                        if c.was_selecting {
                            c.sync_sel_frames = c.sync_sel_frames.max(2);
                            cx.notify();
                        }
                    }
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                let p = paths.paths().to_vec();
                this.interaction.drag_count = 0;
                if !p.is_empty() && this.lib.is_some() {
                    // 在某文件夹视图下拖入文件，默认直接归入该文件夹！
                    let target = this.current_folder_id();
                    this.start_import_into(vec![ImportSource::Paths(p)], target);
                }
                cx.notify();
            }))
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, ev: &DragMoveEvent<ExternalPaths>, _window, cx| {
                    this.interaction.drag_count = ev.drag(cx).paths().len();
                    cx.notify();
                },
            ))
            .on_drag_move::<DragItems>(cx.listener(
                |this, ev: &DragMoveEvent<DragItems>, window, cx| {
                    if ev.event.pressed_button != Some(MouseButton::Left) {
                        this.cancel_compare_drag(window, cx);
                        return;
                    }
                    let pos = ev.event.position;
                    let vp = window.viewport_size();
                    let local = (pos.x.as_f32(), pos.y.as_f32());
                    let viewport = (vp.width.as_f32(), vp.height.as_f32());
                    let ids = ev.drag(cx).ids.clone();
                    this.note_compare_drag_library(ids, local, viewport, window, cx);
                    cx.notify();
                },
            ))
            .on_drag_move::<DragQuietImages>(cx.listener(
                |this, ev: &DragMoveEvent<DragQuietImages>, window, cx| {
                    if ev.event.pressed_button != Some(MouseButton::Left) {
                        this.cancel_compare_drag(window, cx);
                        return;
                    }
                    let pos = ev.event.position;
                    let vp = window.viewport_size();
                    let local = (pos.x.as_f32(), pos.y.as_f32());
                    let viewport = (vp.width.as_f32(), vp.height.as_f32());
                    let items = ev.drag(cx).items.clone();
                    this.note_compare_drag_quiet(items, local, viewport, window, cx);
                    cx.notify();
                },
            ));
        if crate::palette::glass_enabled() && !is_fullscreen {
            // 与原生玻璃共用动画帧宽度，实体基底只覆盖内容区。
            let base_left = crate::palette::glass_base_left(glass_sidebar_w);
            root = root.child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .bottom(px(-2.))
                    .left(px(base_left))
                    .right(px(-2.))
                    .bg(self.palette.canvas),
            );
        }
        root = root.child(sidebar).children(sb_splitter).child(content);

        // 网页版快滚：本帧有缩略图因单帧配额被推迟，补一帧让骨架卡片依次平滑加载。
        // 离屏休眠时绝不补帧，避免 iframe 在后台空转。
        #[cfg(target_family = "wasm")]
        let thumb_deferred = self.web_demo_visible && self.library.thumbs.gate.deferred;
        #[cfg(not(target_family = "wasm"))]
        let thumb_deferred = self.library.thumbs.gate.deferred;
        if thumb_deferred {
            window.request_animation_frame();
        }

        if let Some(rp) = reader_pane {
            // 剪藏三栏：列表 | 阅读区（随文边注贴在阅读区留白）| 信息栏（并排分栏）。
            root = root.children(feed_splitter).child(rp);
        }
        root = root.children(inspector_splitter).child(inspector);

        // 窗口根统一承接焦点与键盘：挂在最外层 wrapper 上，即使焦点悬空/失联
        // 也能收到捕获阶段快捷键；全局搜索层放在所有内容浮层之后，盖在阅读器等之上。
        let compare_drag_watcher = self.render_compare_drag_watcher(cx);
        let compare_drag_hint = self.render_compare_drag_hint();
        let outer = div()
            .size_full()
            .relative()
            .child(compare_drag_watcher)
            .track_focus(&focus)
            .capture_action::<Escape>(cx.listener(|this, _: &Escape, window, cx| {
                let composing = this.any_input_composing(cx);
                crate::app::key_scope::record_ime_action(
                    composing,
                    &this.window_controls.ime_key_consumed,
                );
                if composing {
                    // Escape 仍放行给 InputState unmark；若下层 action 消费后跳过 keydown，
                    // 由本轮 effect 末尾复位捕获标记与各层局部标记。
                    this.schedule_ime_consumed_reset(window, cx);
                }
            }))
            .capture_action::<Enter>(cx.listener(|this, _: &Enter, _, cx| {
                let composing = this.any_input_composing(cx);
                if crate::app::key_scope::capture_ime_enter_action(
                    composing,
                    &this.window_controls.ime_key_consumed,
                ) {
                    // Enter 组字确认不得让多行输入框插入换行或派发 PressEnter 提交；
                    // gpui 会因 stop_propagation 跳过整个 keydown，不能留下等待 keydown
                    // 消费的标记，必须在停传播前同步清零根标记与各层局部标记。
                    this.clear_ime_consumed_markers();
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                // IME 组字中的 Esc/Enter 必须在最外层捕获阶段整层吞掉：
                // gpui InputState 的 Escape/Enter action 已先执行并 unmark，keydown
                // 时 `is_composing()` 往往已为 false；此处依赖 action 捕获阶段记下的标记，
                // 并先于 root_popup 等兄弟/冒泡监听处理，避免误关输入层、丢批注草稿或关闭浮层。
                let key = ev.keystroke.key.as_str();
                let ime_key = matches!(key, "escape" | "enter" | "return");
                let composing_now = ime_key && this.any_input_composing(cx);
                if crate::app::key_scope::consume_ime_keydown(
                    key,
                    &this.window_controls.ime_key_consumed,
                    composing_now,
                ) {
                    this.clear_ime_consumed_markers();
                    cx.stop_propagation();
                    return;
                }
                if this.video.close_guard_open {
                    this.handle_key(ev, window, cx);
                    cx.stop_propagation();
                    return;
                }
                // 退出草稿确认层与右键/内联本地视频删除确认层：模态锁住背景，按键只在层内消费。
                if this.exit.draft_guard_open()
                    || (this.storage.video_manager.confirm.is_some()
                        && !this.storage.video_manager.open)
                {
                    this.handle_key(ev, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.pair_prompt_modal_open() || !this.modal.recapture_queue.is_empty() {
                    this.handle_key(ev, window, cx);
                    cx.stop_propagation();
                    return;
                }
                #[cfg(not(target_family = "wasm"))]
                if this.cloud_sync.history_open {
                    this.handle_cloud_history_key(ev, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.migration.open {
                    if !ev.is_held {
                        this.handle_migration_key(
                            ev.keystroke.key.as_str(),
                            ev.keystroke.modifiers.shift,
                            window,
                            cx,
                        );
                    }
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "escape" && this.cancel_compare_drag(window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.handle_shortcut_recording_capture(ev, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.handle_app_quit_shortcut(ev, window, cx) {
                    return;
                }
                if this.handle_app_menu_shortcut_capture(ev, window, cx) {
                    return;
                }
                if this.handle_quick_jump_capture(ev, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if this.handle_focus_cycle(ev, window, cx)
                    || this.handle_global_search_capture(ev, window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key(ev, window, cx);
            }))
            .on_key_up(cx.listener(|this, ev: &KeyUpEvent, _, cx| {
                this.handle_key_up(ev, cx);
            }))
            .child(root)
            .children(annotation_margin)
            .children(annotation_peek)
            .children(annotation_hand)
            .children(sel_popover)
            .children(translate_bubble)
            .children(root_popup)
            .children(inspector_popover)
            .children(drag)
            .children(image_pick)
            .children(dialog)
            .children(overlay)
            .children(snapshot_image)
            .children(ctx_menu)
            .children(icon_picker)
            .children(reader)
            .children(settings_dlg)
            .children(quiet_dlg)
            .children(migration_dlg)
            .children(quiet_versions_dlg)
            .children(quiet_repo_picker)
            .children(obsidian_picker)
            .children(welcome)
            .children(search_panel)
            .children(quick_jump)
            .children(cloud_history_dlg)
            .children(export_over_search_layer)
            .children(notice_layers)
            .children(video_orb)
            .children(video_lightbox)
            .children(media_notes_panel)
            .children(media_notes_editor)
            .children(recapture_dialog)
            .children(video_close_guard)
            .children(video_release_confirm)
            .children(exit_draft_guard)
            .children(window_controls)
            .children(compare_drag_hint);
        outer.into_any_element()
    }
}
