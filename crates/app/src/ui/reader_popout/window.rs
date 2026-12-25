//! 独立阅读窗视图：精简顶栏（置顶 📌 / … 菜单 / 关闭）+ 复用同一阅读器舞台 + 外部删除安全态。
//!
//! 正文、排版字号、划词高亮、Quiet 右侧无框批注、双语翻译 / 划词轻译、目录与导出
//! 全部直接调用主窗口同一套 `render_reader_pane` 与批注浮层，绝不复制阅读器代码。

use super::logic::*;
use crate::api::ItemId;
use crate::palette::RADIUS_BUTTON;
use crate::ui::menu::menu_item;
use crate::ui::widgets::{icon_el, pill_icon_btn_shell, pill_label_btn_shell, popup_shadow};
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
        let top_bar = self.render_popout_top_bar(window, cx);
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
        #[cfg(not(target_family = "wasm"))]
        let cloud_history_dlg = self.render_cloud_history_modal(window, cx);
        #[cfg(target_family = "wasm")]
        let cloud_history_dlg: Option<Div> = None;
        let notice_layers = self.render_notice_layers(window, cx);
        root.child(top_bar)
            .child(pane)
            .children(annotation_margin)
            .children(annotation_peek)
            .children(annotation_hand)
            .children(sel_popover)
            .children(translate_bubble)
            .children(root_popup)
            .children(dialog)
            .children(settings_dlg)
            .children(quiet_dlg)
            .children(quiet_versions_dlg)
            .children(search_panel)
            .children(quick_jump)
            .children(cloud_history_dlg)
            .children(notice_layers)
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

    fn popout_icon_btn(
        &mut self,
        key: &'static str,
        icon: IconName,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        pill_icon_btn_shell(key, icon, active, true, hover, &p).on_hover(cx.listener(
            move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            },
        ))
    }

    fn render_popout_top_bar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let title = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .map(|item| item.title.clone())
            .unwrap_or_else(|| crate::i18n::t("独立阅读窗").to_string());
        let pinned = self.reader_popout.as_ref().is_some_and(|pop| pop.pinned);
        let menu_open = self.reader_popout.as_ref().is_some_and(|pop| pop.menu_open);
        let pin_btn = self
            .popout_icon_btn("popout:pin", IconName::Pin, pinned, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_popout_menu(cx);
                this.toggle_popout_pin(window, cx);
            }));
        let menu_btn = self
            .popout_icon_btn("popout:more", IconName::Ellipsis, menu_open, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_popout_menu(cx);
            }));
        let close_btn = self
            .popout_icon_btn("popout:close", IconName::X, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_reader_popout(window, cx);
            }));
        let mut bar = h_flex()
            .relative()
            .h(px(40.))
            .flex_shrink_0()
            .px(px(12.))
            .gap(px(6.))
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .bg(p.canvas)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .items_center()
                    .gap(px(6.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon_el(IconName::AppWindow, 13., p.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title),
                    ),
            )
            .child(pin_btn)
            .child(menu_btn)
            .child(close_btn);
        if menu_open && let Some(menu) = self.render_popout_menu(cx) {
            bar = bar.child(menu);
        }
        bar
    }

    fn render_popout_menu(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let has_snapshot = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.snapshot.is_some());
        let has_url = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .and_then(|item| item.source_url.as_deref())
            .is_some_and(|url| !url.trim().is_empty());
        let entries = popout_menu_entries(has_url, has_snapshot);
        let base = v_flex()
            .absolute()
            .top(px(42.))
            .right(px(10.))
            .w(px(236.))
            .p(px(4.))
            .rounded(px(RADIUS_BUTTON))
            .bg(p.raised)
            .occlude();
        let mut panel = crate::ui::widgets::with_hairline_border(base, p.card_border)
            .shadow(popup_shadow(p.is_dark));
        for entry in entries {
            let (key, icon, label) = match entry {
                PopoutMenuEntry::LocateInMain => (
                    "pop:popout:locate",
                    IconName::AppWindow,
                    crate::i18n::t("在主窗口中定位"),
                ),
                PopoutMenuEntry::ViewSnapshot => (
                    "pop:popout:snapshot",
                    IconName::Eye,
                    crate::i18n::t("查看网页快照"),
                ),
                PopoutMenuEntry::OpenOriginal => (
                    "pop:popout:origin",
                    IconName::Globe,
                    crate::i18n::t("在浏览器打开原网页"),
                ),
            };
            let hover = self.hover_value(key);
            let row = menu_item(key, icon, label, None, false, &p, hover, cx);
            let row = match entry {
                PopoutMenuEntry::LocateInMain => row.on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.popout_locate_in_main(false, cx);
                        this.grid_focus.focus(window, cx);
                    },
                )),
                PopoutMenuEntry::ViewSnapshot => row.on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.popout_locate_in_main(true, cx);
                        this.grid_focus.focus(window, cx);
                    },
                )),
                PopoutMenuEntry::OpenOriginal => row.on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.popout_open_original(cx);
                        this.grid_focus.focus(window, cx);
                    },
                )),
            };
            panel = panel.child(row);
        }
        Some(panel)
    }

    fn popout_locate_in_main(&mut self, prefer_snapshot: bool, cx: &mut Context<Self>) {
        let Some(id) = self.reader_popout.as_ref().map(|pop| pop.clip_id.clone()) else {
            return;
        };
        self.close_popout_menu(cx);
        #[cfg(not(target_family = "wasm"))]
        if let Some(main) = crate::app::run::main_window(cx) {
            let _ = main.handle.update(cx, |_, window, cx| {
                let _ = main
                    .view
                    .update(cx, |main, cx| main.locate_clip_in_main(&id, prefer_snapshot, cx));
                window.activate_window();
            });
            cx.notify();
            return;
        }
        let _ = prefer_snapshot;
        cx.notify();
    }

    fn popout_open_original(&mut self, cx: &mut Context<Self>) {
        let url = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .and_then(|item| item.source_url.clone())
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
