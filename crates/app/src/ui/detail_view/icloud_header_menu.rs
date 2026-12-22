//! iCloud 照片详情顶栏的下拉菜单与按钮构建（渲染主流程见 `icloud_header.rs`）。

use super::icloud_header::{DetailHeaderFocus, HeaderMenuAction, MenuRow, TIP_GROUP};
use super::*;
use crate::keymap::KeyMods;
use crate::state::apple_live::AppleLivePhase;
use crate::ui::metrics;
use crate::ui::menu::{menu_item_with_icon, menu_panel, menu_text_item};
use crate::ui::overlay::live_photo::live_action_label;
use crate::ui::shared::pill::{pill_button_bg, pill_icon_fg};
use crate::ui::tooltip::TipPlacement;
use crate::ui::widgets::{
    live_motion_icon, pill_icon_btn_shell, with_icon_tip,
};
use crate::DetailHeaderMenu;
use gpui_kit::assets::IconName;

impl AppView {
    pub(super) fn icloud_header_button(
        &self,
        key: &'static str,
        icon: IconName,
        active: bool,
        enabled: bool,
        focus: &FocusHandle,
        placement: TipPlacement,
        label: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let btn = pill_icon_btn_shell(key, icon, active, enabled, hover, &p).flex_shrink_0();
        let btn = if enabled {
            btn.track_focus(focus)
                .tab_index(0)
                .focus_visible(move |s| s.bg(p.accent_soft))
        } else {
            btn
        };
        let btn = btn
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter(TIP_GROUP, key);
                } else {
                    this.tip_leave(TIP_GROUP, key);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tip_press(TIP_GROUP, key);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        if enabled {
            with_icon_tip(btn, &p, self.active_tip(), key, placement, label, None)
        } else {
            btn
        }
    }

    pub(super) fn icloud_live_button(
        &self,
        index: usize,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        self.live_preview_target(index)?;
        let p = self.palette;
        let phase = self.quiet.apple.live.phase().clone();
        let playing = matches!(phase, AppleLivePhase::Playing);
        let preparing = matches!(phase, AppleLivePhase::Preparing);
        let key = "detail:apple-live";
        let hover = self.hover_value(key);
        let fg = pill_icon_fg(playing, true, hover, &p);
        let bg = pill_button_bg(playing, true, hover, &p);
        let click_focus = focus.clone();
        let btn = div()
            .id(key)
            .relative()
            .flex_shrink_0()
            .w(px(metrics::TOOLBAR_PILL_BTN_W))
            .h(px(metrics::TOOLBAR_PILL_BTN_H))
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .opacity(if preparing { ICLOUD_LIVE_PREPARING_OPACITY } else { 1.0 })
            .track_focus(focus)
            .tab_index(0)
            .focus_visible(move |s| s.bg(p.accent_soft))
            .child(live_motion_icon(metrics::ICON_TOOLBAR, fg))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter(TIP_GROUP, key);
                } else {
                    this.tip_leave(TIP_GROUP, key);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tip_press(TIP_GROUP, key);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_detail_header_menu();
                click_focus.focus(window, cx);
                this.click_apple_live(index, cx);
                cx.notify();
            }));
        Some(with_icon_tip(
            btn,
            &p,
            self.active_tip(),
            key,
            TipPlacement::BelowRight,
            live_action_label(&phase),
            None,
        ))
    }

    pub(super) fn build_zoom_menu(
        &mut self,
        focus: &DetailHeaderFocus,
        trigger: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<MenuRow>) {
        let p = self.palette;
        let mut panel = menu_panel("detail:zoom-menu", ICLOUD_DETAIL_MENU_W);
        panel.block();
        let mut rows = Vec::new();
        let entries = [
            (
                "detail:zoom:fit",
                crate::i18n::t("适应窗口").to_string(),
                crate::ui::shortcuts::command_combo_label("gallery.fit"),
                focus.row_fit.clone(),
                HeaderMenuAction::Fit,
            ),
            (
                "detail:zoom:actual",
                crate::i18n::t("原始像素 1:1").to_string(),
                crate::ui::shortcuts::command_combo_label("gallery.actual"),
                focus.row_actual.clone(),
                HeaderMenuAction::Actual,
            ),
        ];
        for (key, label, shortcut, handle, action) in entries {
            let hover = self.hover_value(key);
            let click_trigger = trigger.clone();
            let click_action = action.clone();
            let row = menu_text_item(key, label, Some(shortcut.as_str()), &p, hover, cx)
                .track_focus(&handle)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.run_icloud_header_action(click_action.clone(), &click_trigger, window, cx);
                }));
            rows.push(MenuRow { handle, action });
            panel.push(row, metrics::menu::ROW_H);
        }
        (panel.render(&p), rows)
    }

    pub(super) fn build_tools_menu(
        &mut self,
        index: usize,
        focus: &DetailHeaderFocus,
        trigger: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<MenuRow>) {
        let p = self.palette;
        let mut panel = menu_panel("detail:tools-menu", ICLOUD_DETAIL_MENU_W);
        panel.block();
        let mut rows = Vec::new();
        let (_, more) = icloud_detail_tool_placement(
            true,
            self.live_preview_target(index).is_some(),
            self.preview_reveal_target(index).is_some(),
        );
        for tool in more {
            let (key, icon, label, handle, action) = match tool {
                IcloudDetailTool::Live => {
                    if self.live_preview_target(index).is_none() {
                        continue;
                    }
                    let phase = self.quiet.apple.live.phase().clone();
                    let playing = matches!(phase, AppleLivePhase::Playing);
                    let color = if playing {
                        p.accent
                    } else {
                        p.text_secondary
                    };
                    (
                        "detail:tools:live",
                        live_motion_icon(metrics::menu::ICON, color).into_any_element(),
                        live_action_label(&phase).to_string(),
                        focus.row_live.clone(),
                        HeaderMenuAction::Live(index),
                    )
                }
                IcloudDetailTool::Compare => (
                    "detail:tools:compare",
                    icon_el(IconName::AppWindow, metrics::menu::ICON, p.text_secondary)
                        .into_any_element(),
                    crate::i18n::t("在独立对照窗中打开").to_string(),
                    focus.row_compare.clone(),
                    HeaderMenuAction::Compare(index),
                ),
                IcloudDetailTool::Reveal => {
                    let Some(target) = self.preview_reveal_target(index) else {
                        continue;
                    };
                    (
                        "detail:tools:reveal",
                        icon_el(IconName::FolderOpen, metrics::menu::ICON, p.text_secondary)
                            .into_any_element(),
                        crate::i18n::t("在文件夹中显示").to_string(),
                        focus.row_reveal.clone(),
                        HeaderMenuAction::Reveal(target),
                    )
                }
                IcloudDetailTool::Info => continue,
            };
            let hover = self.hover_value(key);
            let click_trigger = trigger.clone();
            let click_action = action.clone();
            let row = menu_item_with_icon(key, icon, label, None, false, &p, hover, cx)
                .track_focus(&handle)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.run_icloud_header_action(click_action.clone(), &click_trigger, window, cx);
                }));
            rows.push(MenuRow { handle, action });
            panel.push(row, metrics::menu::ROW_H);
        }
        (panel.render(&p), rows)
    }

    fn run_icloud_header_action(
        &mut self,
        action: HeaderMenuAction,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_detail_header_menu();
        trigger.focus(window, cx);
        match action {
            HeaderMenuAction::Fit => self.overlay_reset_fit(),
            HeaderMenuAction::Actual => self.overlay_set_actual(),
            HeaderMenuAction::Live(index) => self.click_apple_live(index, cx),
            HeaderMenuAction::Compare(index) => {
                let source = self.preview_source();
                let anchor = crate::ui::compare_window::window_center_global(window);
                self.open_compare_window_for_preview_source(source, index, Some(anchor), cx);
            }
            HeaderMenuAction::Reveal(target) => self.reveal_preview_target(target),
        }
        cx.notify();
    }

    fn handle_icloud_menu_key(
        &mut self,
        ev: &KeyDownEvent,
        kind: DetailHeaderMenu,
        trigger: &FocusHandle,
        first_row: &FocusHandle,
        rows: &[MenuRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let key_mods = KeyMods::from_gpui(mods);
        let composing = self.any_input_composing(cx);
        if self.detail_header_menu() != Some(kind) {
            if detail_trigger_opens_menu(key, key_mods, ev.is_held, composing) {
                self.open_detail_header_menu(kind, trigger.clone());
                first_row.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let matches_zoom_shortcut = !ev.is_held
            && (self.shortcut_matches("gallery.fit", key, mods)
                || self.shortcut_matches("gallery.actual", key, mods));
        match detail_menu_key_action(key, key_mods, ev.is_held, composing, matches_zoom_shortcut) {
            DetailMenuKeyAction::CloseMenu => {
                self.close_detail_header_menu();
                trigger.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            DetailMenuKeyAction::PrevRow | DetailMenuKeyAction::NextRow => {
                let n = rows.len();
                if n > 0 {
                    let prev = matches!(
                        detail_menu_key_action(key, key_mods, ev.is_held, composing, false),
                        DetailMenuKeyAction::PrevRow
                    );
                    let current = rows.iter().position(|row| row.handle.is_focused(window));
                    let next = if prev {
                        (current.unwrap_or(0) + n - 1) % n
                    } else {
                        current.map_or(0, |i| (i + 1) % n)
                    };
                    rows[next].handle.focus(window, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            DetailMenuKeyAction::Activate => {
                if let Some(row) = rows.iter().find(|row| row.handle.is_focused(window)) {
                    let action = row.action.clone();
                    self.run_icloud_header_action(action, trigger, window, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            DetailMenuKeyAction::PassThroughShortcut => {
                self.close_detail_header_menu();
                trigger.focus(window, cx);
                cx.notify();
            }
            DetailMenuKeyAction::Swallow => {
                cx.stop_propagation();
            }
        }
    }

    pub(super) fn capture_icloud_menu_keys(
        wrap: Stateful<Div>,
        kind: DetailHeaderMenu,
        trigger: FocusHandle,
        first_row: FocusHandle,
        rows: Vec<MenuRow>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        wrap.capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
            this.handle_icloud_menu_key(ev, kind, &trigger, &first_row, &rows, window, cx);
        }))
    }
}
