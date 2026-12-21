//! Overlay dialog.

use super::*;
use crate::ui::settings_modal::{button_shell, SettingsButtonKind, SettingsStyle};

impl AppView {
    pub(crate) fn danger_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.modal.dialog.as_ref() else { return false };
        if d.input.is_some() || !dialog_meta(&d.kind, self.space).danger { return false; }
        let mods = ev.keystroke.modifiers;
        if d.closing || d.busy || ev.is_held || mods.control || mods.platform || mods.alt { return true; }
        match ev.keystroke.key.as_str() {
            "tab" | "left" | "right" if self.dialog_validation(cx).can_confirm => {
                if let Some(d) = &mut self.modal.dialog {
                    d.confirm_selected = !d.confirm_selected;
                    cx.notify();
                }
            }
            "escape" => self.cancel_dialog(cx),
            "enter" | "return" | "space" if !mods.shift => {
                if d.confirm_selected { self.confirm_dialog(cx); } else { self.cancel_dialog(cx); }
            }
            _ => {}
        }
        true
    }

    pub(crate) fn dialog_validation(&self, cx: &Context<Self>) -> DialogValidation {
        let Some(d) = self.modal.dialog.as_ref() else {
            return DialogValidation {
                error: None,
                can_confirm: false,
                value: String::new(),
            };
        };
        let raw = d
            .input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        dialog_validate_for_state(&d.kind, &raw, &self.collection.folders, &self.collection.tags, self.space, d.closing)
    }

    pub fn render_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.modal.dialog.as_ref()?;
        let p = self.palette;
        let ms = SettingsStyle::for_palette(p.is_dark);
        let prog = d.anim.value.clamp(0.0, 1.0);
        let input = d.input.clone();
        let input_value = input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let validation = dialog_validate_for_state(
            &d.kind,
            &input_value,
            &self.collection.folders,
            &self.collection.tags,
            self.space,
            d.closing,
        );
        let meta = dialog_meta(&d.kind, self.space);
        let danger_confirm_only = meta.danger && input.is_none();
        let selected = d.confirm_selected && !d.busy && validation.can_confirm;
        let focused = d.input_focused;
        let busy = d.busy;
        let op_error = d.error.clone();
        let can_confirm = validation.can_confirm && !busy;
        let target = if selected { &self.danger_focus } else { &self.dialog_focus };
        if input.is_none() && !d.closing && !target.is_focused(window) {
            if self.modal.return_focus.is_none() && !self.dialog_focus.is_focused(window) && !self.danger_focus.is_focused(window) {
                self.modal.return_focus = window.focused(cx);
            }
            target.focus(window, cx);
        }
        let error = validation.error.clone().unwrap_or_default();
        let has_error = !error.is_empty();

        let close_key = "dlg:close";
        let cancel_key = "dlg:cancel";
        let ok_key = "dlg:confirm";
        let clear_key = "dlg:clear";
        let close_hover = self.hover_value(close_key);
        let cancel_hover = self.hover_value(cancel_key);
        let ok_hover = self.hover_value(ok_key);
        let clear_hover = self.hover_value(clear_key);

        let (icon_bg, icon_fg) = if meta.danger {
            (alpha_mul(ms.danger, 0.10), ms.danger)
        } else {
            (ms.group_bg, ms.text2)
        };
        let icon_badge = div()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(icon_bg)
            .child(icon_el(meta.icon, 14.5, icon_fg));

        let mut title_block = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ms.text_strong)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta.title.clone()),
            );
        if !meta.subtitle.is_empty() {
            title_block = title_block.child(
                div()
                    .text_size(px(11.5))
                    .text_color(ms.text2)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta.subtitle.clone()),
            );
        }

        let close = div()
            .id(close_key)
            .w(px(metrics::TOOLBAR_PILL_BTN_H))
            .h(px(metrics::TOOLBAR_PILL_BTN_H))
            .rounded_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(mix(ms.group_bg, ms.hover, close_hover))
            .child(icon_el(
                IconName::X,
                15.,
                mix(ms.text3, ms.text_strong, close_hover),
            ))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target(close_key, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cancel_dialog(cx);
            }));

        let header = h_flex()
            .flex_shrink_0()
            .pt(px(14.))
            .pb(px(11.))
            .px(px(18.))
            .gap(px(10.))
            .items_center()
            .child(icon_badge)
            .child(title_block)
            .child(close);

        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(18.))
            .pt(px(1.))
            .pb(px(15.))
            .gap(px(8.));
        if let Some(desc) = meta.body.clone() {
            body = body.child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .text_color(ms.text2)
                    .child(desc),
            );
        }

        if meta.has_input {
            if let Some(input) = input.clone() {
                let shell_border = if has_error {
                    ms.danger
                } else if focused {
                    ms.border_focus
                } else {
                    ms.border_soft
                };
                let input_icon = meta.input_icon.unwrap_or(IconName::Folder);
                let mut shell = h_flex()
                    .h(px(32.))
                    .px(px(10.))
                    .gap(px(8.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(ms.group_bg)
                    .border_1()
                    .border_color(shell_border)
                    .items_center()
                    .child(icon_el(input_icon, 14., ms.text3))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&input).appearance(false)),
                    );
                if !input_value.is_empty() {
                    let clear_input = input.clone();
                    shell = shell.child(
                        div()
                            .id(clear_key)
                            .w(px(20.))
                            .h(px(20.))
                            .rounded(px(5.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(alpha_mul(ms.hover, clear_hover))
                            .child(icon_el(
                                IconName::X,
                                11.,
                                mix(ms.text3, ms.text_strong, clear_hover),
                            ))
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                this.set_hover_target(clear_key, if *hovered { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                                clear_input.update(cx, |state, cx| {
                                    state.set_value("", window, cx);
                                });
                                let focus = clear_input.read(cx).focus_handle(cx);
                                focus.focus(window, cx);
                                cx.notify();
                            })),
                    );
                }
                body = body.child(shell);
                // 固定高度错误槽位：出现/消失错误提示时弹窗高度不变，避免整卡上下跳动。
                body = body.child(
                    h_flex()
                        .h(px(18.))
                        .w_full()
                        .gap(px(5.))
                        .items_center()
                        .when(has_error, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .child(icon_el(IconName::CircleAlert, 12., ms.danger)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(11.5))
                                    .line_height(relative(1.4))
                                    .text_color(ms.danger)
                                    .child(error.clone()),
                            )
                        }),
                );
            }
        }

        let keycap = |label: &str| {
            div()
                .h(px(18.))
                .px(px(5.))
                .rounded(px(5.))
                .bg(ms.control_bg)
                .border_1()
                .border_color(ms.border_soft)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(ms.text2)
                .child(label.to_string())
        };
        // Enter 用项目图标而不是 Unicode 字符，避免不同系统字体把它渲染成小方点。
        let enter_keycap = div()
            .h(px(18.))
            .px(px(5.))
            .rounded(px(5.))
            .bg(ms.control_bg)
            .border_1()
            .border_color(ms.border_soft)
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(IconName::CornerDownLeft, 10., ms.text2));
        let mut hint = h_flex()
            .gap(px(6.))
            .items_center()
            .text_size(px(11.))
            .text_color(ms.text3);
        if !danger_confirm_only {
            hint = hint.child(enter_keycap).child(meta.confirm_label);
        }
        let hint = hint.child(keycap("Esc")).child(crate::i18n::t("取消"));

        let cancel = button_shell(
            &ms,
            cancel_key,
            SettingsButtonKind::Secondary,
            if busy { 0. } else { cancel_hover },
            !busy,
        )
        .when(danger_confirm_only, |b| b.track_focus(&self.dialog_focus)
            .when(!selected, |b| b.border_color(p.accent)))
        .child(crate::i18n::t("取消"))
        .when(!busy, |button| {
            button
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(cancel_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cancel_dialog(cx);
                }))
        });

        let confirm = button_shell(
            &ms,
            ok_key,
            if meta.danger {
                SettingsButtonKind::Danger
            } else {
                SettingsButtonKind::Primary
            },
            if can_confirm { ok_hover } else { 0. },
            can_confirm,
        )
        .when(danger_confirm_only, |b| b.track_focus(&self.danger_focus)
            .when(selected, |b| b.shadow(crate::ui::shared::pill::focus_ring(p.accent))))
        .child(if busy {
            crate::i18n::t("正在删除…")
        } else {
            meta.confirm_label
        })
        .when(can_confirm, |button| {
            button
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(ok_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.confirm_dialog(cx);
                }))
        });

        let footer = v_flex()
            .flex_shrink_0()
            .children(op_error.map(|err| {
                div()
                    .px(px(18.))
                    .py(px(6.))
                    .text_size(px(11.5))
                    .text_color(ms.danger)
                    .child(err)
            }))
            .child(
                h_flex()
            .justify_between()
            .items_center()
            .px(px(18.))
            .pt(px(12.))
            .pb(px(14.))
            .border_t_1()
            .border_color(ms.divider)
            .child(hint)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(cancel)
                    .child(confirm),
            ),
            );

        let shell = v_flex()
            .w(px(388.))
            .max_h(px((self.viewport_h - 32.0).max(180.0)))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(ms.modal_bg)
            .shadow(ms.dialog_shadow.clone())
            .when(!danger_confirm_only, |shell| shell.track_focus(&self.dialog_focus))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            // GPUI 先派发 KeyBinding Action，再派发 capture_key_down。输入框组合态
            // 下的 Esc 会先被 InputState 的 Escape action unmark 并 propagate，
            // 到 key_down 时 is_composing 已变 false；因此在 action capture 阶段
            // 先记下「本次 Esc/Enter 属于 IME」，key_down 只消费标记、不关窗/提交。
            .capture_action::<Escape>({
                let input = input.clone();
                let consumed = d.ime_key_consumed.clone();
                move |_, _, cx| {
                    if input
                        .as_ref()
                        .map(|input| input.read(cx).is_composing())
                        .unwrap_or(false)
                    {
                        consumed.set(true);
                    }
                }
            })
            .capture_action::<Enter>({
                let input = input.clone();
                let consumed = d.ime_key_consumed.clone();
                move |_, _, cx| {
                    if input
                        .as_ref()
                        .map(|input| input.read(cx).is_composing())
                        .unwrap_or(false)
                    {
                        consumed.set(true);
                    }
                }
            })
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.danger_key(ev, cx) {
                    cx.stop_propagation();
                    return;
                }
                let key = ev.keystroke.key.as_str();
                if !matches!(key, "escape" | "enter" | "return") {
                    return;
                }
                let consumed = this
                    .modal.dialog
                    .as_ref()
                    .map(|d| d.ime_key_consumed.replace(false))
                    .unwrap_or(false);
                let composing = this
                    .modal.dialog
                    .as_ref()
                    .and_then(|d| d.input.as_ref())
                    .map(|input| input.read(cx).is_composing())
                    .unwrap_or(false);
                let closing = this
                    .modal.dialog
                    .as_ref()
                    .map(|d| d.closing)
                    .unwrap_or(false);
                let mods = ev.keystroke.modifiers;
                if consumed
                    || composing
                    || closing
                    || ev.is_held
                    || mods.shift
                    || mods.control
                    || mods.platform
                    || mods.alt
                {
                    cx.stop_propagation();
                    return;
                }
                match key {
                    "escape" => {
                        this.cancel_dialog(cx);
                        cx.stop_propagation();
                    }
                    "enter" | "return" => {
                        if this.dialog_validation(cx).can_confirm {
                            this.confirm_dialog(cx);
                        }
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .opacity(prog)
            .mt(px(8.0 * (1.0 - prog)))
            .child(header)
            .child(body)
            .child(footer);

        // 输入框聚焦时，Enter 只由 shell 的 capture_key_down 提交（InputEvent::PressEnter
        // 不再触发 confirm_dialog）；Esc 组合态由上面的 capture_action 标记后放行给
        // InputState unmark，key_down 只消费标记，绝不关窗或误提交。

        // 屏幕正中央 + 保留固定高度错误槽位：验证提示出现/消失时弹窗高度零跳变。
        Some(
            crate::ui::shared::modal_shell::frame()
                .flex()
                .items_center()
                .justify_center()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .bg(hsla(
                    0.,
                    0.,
                    0.,
                    crate::ui::shared::modal_shell::scrim_alpha(p.is_dark) * prog,
                ))
                .child(shell),
        )
    }

    // ---------- 欢迎页 / 库切换 ----------

    /// 首次建库与切换库统一渲染悬浮卡片引导层；`can_cancel` 决定可关闭与切换文案。
    pub fn render_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.welcome.as_ref()?;
        Some(self.render_first_run_onboarding(window, cx))
    }

    pub fn render_drag_overlay(&mut self, n: usize) -> Option<Div> {
        if n == 0 {
            return None;
        }
        let p = self.palette;
        let msg = if let Some(fid) = self.current_folder_id() {
            let fname = self
                .collection.folders
                .iter()
                .find(|f| f.id == fid)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| crate::i18n::t("当前文件夹").into());
            crate::i18n::tf("松开以导入 {n} 个项目到「{fname}」", &[("n", format!("{}", n)), ("fname", format!("{}", fname))])
        } else {
            crate::i18n::tf("松开以导入 {n} 个项目到图库（或直接拖到左侧任意文件夹）", &[("n", format!("{}", n))])
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.14))
                .child(
                    div()
                        .px(px(24.))
                        .py(px(16.))
                        .rounded(px(RADIUS_DIALOG))
                        .bg(p.raised)
                        .border_2()
                        .border_color(p.accent)
                        .shadow(popup_shadow(p.is_dark))
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(msg),
                ),
        )
    }
}
