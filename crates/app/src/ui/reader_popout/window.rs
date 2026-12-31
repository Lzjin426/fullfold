//! 独立阅读窗视图：复用共享阅读器单排工具栏与正文舞台 + 外部删除安全态。
//!
//! 独立窗不再自绘第二排标题栏：正文、工具栏（含置顶 / 归档 / 信息栏 / 更多）、排版字号、
//! 划词高亮、Quiet 右侧无框批注、双语翻译 / 划词轻译、目录与导出全部直接走主窗口同一套
//! `render_reader_pane` 与批注浮层，绝不复制阅读器代码。

use super::logic::*;
use crate::api::ItemId;
use crate::ui::widgets::{icon_el, pill_label_btn_shell};
use crate::{AppView, Job};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

impl AppView {
    /// 独立阅读窗根渲染：与主窗口 `Render for AppView` 分流，只渲染纯净正文舞台。
    /// 键盘/IME 与主窗共用 `root_keys::bind_root_keys`，根弹层/导出/确认/设置等浮层同样挂载。
    pub(crate) fn render_clip_reader_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let vp = window.viewport_size();
        self.viewport_w = vp.width.as_f32();
        self.viewport_h = vp.height.as_f32();
        #[cfg(feature = "devtools")]
        {
            crate::devtools::popout_probe::note_window(self, window);
            crate::devtools::touch_state(self, cx);
        }
        self.pump_bg(window, cx);
        self.flush_pending_reader_sync(window, cx);
        self.note_popout_window_size((self.viewport_w, self.viewport_h));
        if !self.focused_once {
            self.grid_focus.focus(window, cx);
            self.focused_once = true;
        }
        self.consume_popup_focus_restore(window, cx);
        let p = self.palette;
        let Some(pop) = self.reader_popout.clone() else {
            return div().size_full().bg(p.canvas);
        };
        let base = v_flex()
            .relative()
            .size_full()
            .bg(p.canvas)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape"
                    && !ev.is_held
                    && this
                        .reader_popout
                        .as_ref()
                        .is_some_and(|pop| pop.menu_open)
                {
                    this.close_popout_menu(cx);
                    cx.stop_propagation();
                }
            }));
        let focus = self.grid_focus.clone();
        let mut root = crate::app::root_keys::bind_root_keys(base, &focus, cx);
        if pop.safe_state != PopoutSafeState::Alive {
            return root.child(self.render_popout_safe_state(window, cx));
        }
        let pane = self.render_reader_pane(window, cx);
        let annotation_margin = self.render_annotation_margin(window, cx);
        let annotation_peek = self.render_annotation_peek(cx);
        let annotation_hand = self.render_annotation_hand_editor(cx);
        let sel_popover = self.render_annotation_toolbar(cx);
        let translate_bubble = self.render_selection_translate(cx);
        let root_popup = self.render_root_popup(window, cx);
        let quiet_dlg = self.render_quiet_export_dialog(window, cx);
        let quiet_versions_dlg = self.render_quiet_versions_dialog(window, cx);
        let settings_dlg = self.render_settings_modal(window, cx);
        let search_panel = self.render_search_panel(window, cx);
        let quick_jump = self.render_quick_jump(window, cx);
        let dialog = self.render_dialog(window, cx);
        let notice_layers = self.render_notice_layers(window, cx);
        let notice_layers: Vec<AnyElement> = notice_layers
            .into_iter()
            .map(|e| self.compose_overlay(e))
            .collect();
        root.child(pane)
            .children(self.compose_overlay_opt(annotation_margin))
            .children(self.compose_overlay_opt(annotation_peek))
            .children(self.compose_overlay_opt(annotation_hand))
            .children(self.compose_overlay_opt(sel_popover))
            .children(self.compose_overlay_opt(translate_bubble))
            .children(self.compose_overlay_opt(root_popup))
            .children(self.compose_overlay_opt(dialog))
            .children(self.compose_overlay_opt(settings_dlg))
            .children(self.compose_overlay_opt(quiet_dlg))
            .children(self.compose_overlay_opt(quiet_versions_dlg))
            .children(self.compose_overlay_opt(search_panel))
            .children(self.compose_overlay_opt(quick_jump))
            .children(notice_layers)
    }

    /// 当前窗口的共享「更多」菜单是否真实打开：独立窗以会话标记为准，
    /// 避免退场动画期间 `navigation.popup` 尚未清零导致快速重开被误判为关闭。
    pub(crate) fn reader_more_menu_open(&self) -> bool {
        if self.reader_popout.is_some() {
            self.reader_popout.as_ref().is_some_and(|pop| pop.menu_open)
        } else {
            self.navigation.popup == Some(crate::PopupKind::ReaderMore)
        }
    }

    /// 独立窗单排工具栏工具清单：复用共享阅读工具并做窄窗收纳；主窗按原样返回。
    pub(crate) fn reader_toolbar_tools(
        &self,
        visible: Vec<&'static str>,
        pane_w: f32,
        mac: bool,
    ) -> Vec<&'static str> {
        if self.reader_popout.is_some() {
            popout_toolbar_tools(visible, popout_toolbar_compact(pane_w), mac)
        } else {
            visible
        }
    }

    pub(crate) fn reader_pin_tip(&self) -> &'static str {
        if self.reader_popout.as_ref().is_some_and(|pop| pop.pinned) {
            crate::i18n::t("取消置顶窗口")
        } else {
            crate::i18n::t("置顶窗口")
        }
    }

    /// 独立窗单排顶栏置顶键：共享图标按钮 + 共享悬停气泡 / 真实矩形探针。
    pub(crate) fn popout_pin_button(
        &mut self,
        btn_w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pinned = self.reader_popout.as_ref().is_some_and(|pop| pop.pinned);
        let mut btn = self
            .reader_tool_btn(
                "popout:pin",
                IconName::Pin,
                "",
                pinned,
                None,
                None,
                btn_w,
            )
            .relative()
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("popout:pin", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "popout:pin");
                } else {
                    this.tip_leave("reader-top", "popout:pin");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "popout:pin");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_popup();
                this.toggle_popout_pin(window, cx);
            }));
        #[cfg(feature = "devtools")]
        {
            btn = btn.child(crate::devtools::named_rect_probe("popout:pin"));
        }
        btn
    }

    /// 非 macOS 平台的窗口关闭键；macOS 使用系统红绿灯，不渲染冗余 X。
    pub(crate) fn popout_close_button(
        &mut self,
        btn_w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut btn = self
            .reader_tool_btn(
                "popout:close",
                IconName::X,
                "",
                false,
                None,
                None,
                btn_w,
            )
            .relative()
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("popout:close", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "popout:close");
                } else {
                    this.tip_leave("reader-top", "popout:close");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "popout:close");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_reader_popout(window, cx);
            }));
        #[cfg(feature = "devtools")]
        {
            btn = btn.child(crate::devtools::named_rect_probe("popout:close"));
        }
        btn
    }

    /// 记忆最近一次独立阅读窗尺寸：连续两帧尺寸一致（拖拽结束）才落盘，避免每帧写盘。
    fn note_popout_window_size(&mut self, size: (f32, f32)) {
        if self.is_fake || size.0 < 1.0 || size.1 < 1.0 {
            return;
        }
        let Some(pop) = &mut self.reader_popout else {
            return;
        };
        if pop.last_size != size {
            pop.last_size = size;
            return;
        }
        let rounded = (size.0.round() as u32, size.1.round() as u32);
        if pop.saved_size == Some(rounded) {
            return;
        }
        pop.saved_size = Some(rounded);
        self.persist_reader_popout_size(rounded.0, rounded.1);
    }

    pub(crate) fn popout_locate_in_main(&mut self, prefer_snapshot: bool, cx: &mut Context<Self>) {
        let Some(id) = self.reader_popout.as_ref().map(|pop| pop.clip_id.clone()) else {
            return;
        };
        self.close_popout_menu(cx);
        #[cfg(not(target_family = "wasm"))]
        if let Some(main) = crate::app::run::main_window(cx) {
            let _ = main.handle.update(cx, |_, window, cx| {
                let _ = main.view.update(cx, |main, cx| {
                    main.locate_clip_in_main(&id, prefer_snapshot, window, cx)
                });
                window.activate_window();
            });
            cx.notify();
            return;
        }
        let _ = prefer_snapshot;
        cx.notify();
    }

    pub(crate) fn popout_open_original(&mut self, cx: &mut Context<Self>) {
        let url = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .and_then(|item| item.open_source_url().map(str::to_string))
            .filter(|url| !url.trim().is_empty());
        self.close_popout_menu(cx);
        if let Some(url) = url {
            self.bg.send(Job::OpenUrl(url));
            self.show_notice(crate::i18n::t("已在浏览器打开原网页").into());
        }
        cx.notify();
    }

    /// 外部删除兜底：柔和提示态，只给「恢复（如可恢复）/ 关闭窗口」，绝不写脏库。
    fn render_popout_safe_state(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let Some(pop) = self.reader_popout.clone() else {
            return div();
        };
        let (glyph, title, desc) = match pop.safe_state {
            PopoutSafeState::Trashed => (
                IconName::Archive,
                crate::i18n::t("这篇剪藏已移入回收站").to_string(),
                crate::i18n::t("独立阅读窗已暂停批注写入；可恢复后继续阅读，或关闭此窗口。")
                    .to_string(),
            ),
            _ => (
                IconName::Trash,
                crate::i18n::t("这篇剪藏已被彻底删除").to_string(),
                crate::i18n::t("正文与批注已随删除移除；此窗口不会再写入图库。").to_string(),
            ),
        };
        let restore_hover = self.hover_value("popout:safe:restore");
        let close_hover = self.hover_value("popout:safe:close");
        let restore_btn = pill_label_btn_shell(
            "popout:safe:restore",
            crate::i18n::t("恢复到图库"),
            true,
            true,
            restore_hover,
            &p,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("popout:safe:restore", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.popout_request_restore(cx)));
        let close_btn = pill_label_btn_shell(
            "popout:safe:close",
            crate::i18n::t("关闭窗口"),
            false,
            true,
            close_hover,
            &p,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("popout:safe:close", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.close_reader_popout(window, cx)),
        );
        let actions = h_flex()
            .gap(px(8.))
            .children(matches!(pop.safe_state, PopoutSafeState::Trashed).then_some(restore_btn))
            .child(close_btn);
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .items_center()
            .justify_center()
            .gap(px(10.))
            .px(px(28.))
            .child(icon_el(glyph, 28., p.text_tertiary))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(p.text_secondary)
                    .text_center()
                    .child(desc),
            )
            .child(actions)
    }

    fn popout_request_restore(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.reader_popout.as_ref().map(|pop| pop.clip_id.clone()) else {
            return;
        };
        #[cfg(not(target_family = "wasm"))]
        if let Some(main) = crate::app::run::main_window(cx) {
            let _ = main.handle.update(cx, |_, window, cx| {
                let _ = main
                    .view
                    .update(cx, |main, cx| main.restore_items(vec![id.clone()], cx));
                window.activate_window();
            });
            return;
        }
        let _ = id;
        self.show_notice(crate::i18n::t("请在主窗口回收站中恢复").into());
        cx.notify();
    }

    fn handle_popout_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.is_held {
            return;
        }
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let platform = crate::platform::caps();
        let overrides = crate::keymap::current_overrides();
        match crate::keymap::window_command(
            key,
            crate::keymap::KeyMods::from_gpui(mods),
            platform,
            &overrides,
        ) {
            Some("window.minimize") => {
                window.minimize_window();
                cx.stop_propagation();
            }
            Some("window.close")
                if !platform.is_windows || overrides.contains_key("window.close") =>
            {
                self.close_reader_popout(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    /// 独立窗自己的写入回包：更新本窗、广播给主窗与其它独立窗，并触发主窗 Quiet / 云 / 统计钩子。
    pub(crate) fn handle_popout_patched(
        &mut self,
        id: ItemId,
        result: std::result::Result<crate::api::Item, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(item) => {
                let mut delta = None;
                let mut prev_highlights = Vec::new();
                if let Some(clip) = &mut self.clip_reader
                    && clip.item.as_ref().is_some_and(|current| current.id == id)
                {
                    prev_highlights = clip
                        .item
                        .as_ref()
                        .map(|current| current.highlights.clone())
                        .unwrap_or_default();
                    let mut next = item.clone();
                    if !next.failed_images_dismissed
                        && let Some(markdown) = clip.markdown.as_deref()
                    {
                        crate::ui::reader_pane::record_remote_images(
                            &mut next.failed_images,
                            markdown,
                        );
                    }
                    delta = Some(ReaderItemDelta::from_item(&next));
                    clip.item = Some(next);
                }
                self.sync_clip_highlights(cx);
                if let Some(delta) = delta {
                    self.sync_popout_patch_to_main(&item, &prev_highlights, delta, cx);
                }
                cx.notify();
            }
            Err(err) => {
                self.show_notice(crate::i18n::tf("修改未保存：{}", &[("0", err)]));
                cx.notify();
            }
        }
    }
}
