//! Overlay dialog.

use super::*;

/// 弹窗顶部固定锚点上限（逻辑像素）：窗口够高时卡片顶部始终钉在这里。
const DIALOG_TOP_ANCHOR: f32 = 36.0;

/// 弹窗顶部锚点：小窗口时向下自适应，常规窗口固定在顶部锚点，绝不随内容高度上下漂移。
pub(crate) fn dialog_top_px(viewport_h: f32) -> f32 {
    DIALOG_TOP_ANCHOR
        .min(((viewport_h - 320.0).max(32.0)) * 0.5)
        .max(12.0)
}

impl AppView {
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
        let focused = d.input_focused;
        let can_confirm = validation.can_confirm;
        // 确认弹窗没有输入实体可聚焦；把焦点放到弹窗壳，保证 Esc/Enter 不依赖
        // 之前的网格焦点是否还在。关闭动画中不再抢焦点。
        if input.is_none() && !d.closing && !self.dialog_focus.is_focused(window) {
            self.dialog_focus.focus(window, cx);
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

        let (icon_bg, icon_border, icon_fg) = if meta.danger {
            (alpha_mul(p.danger, 0.10), alpha_mul(p.danger, 0.26), p.danger)
        } else {
            (p.subtle, p.divider, p.text_secondary)
        };
        let icon_badge = div()
            .w(px(30.))
            .h(px(30.))
            .rounded(px(8.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(icon_bg)
            .border_1()
            .border_color(icon_border)
            .child(icon_el(meta.icon, 15., icon_fg));

        let title_block = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta.title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta.subtitle.clone()),
            );

        let close = div()
            .id(close_key)
            .w(px(26.))
            .h(px(26.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, close_hover))
            .child(icon_el(
                IconName::X,
                13.,
                mix(p.text_tertiary, p.text, close_hover),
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
            .pt(px(16.))
            .pb(px(12.))
            .pl(px(18.))
            .pr(px(16.))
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
            .pt(px(2.))
            .pb(px(16.))
            .gap(px(8.));
        if let Some(desc) = meta.body.clone() {
            body = body.child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .text_color(p.text_secondary)
                    .child(desc),
            );
        }

        if meta.has_input {
            if let Some(input) = input.clone() {
                let shell_bg = if focused || has_error { p.canvas } else { p.subtle };
                let shell_border = if has_error {
                    p.danger
                } else if focused {
                    p.accent
                } else {
                    p.border
                };
                let input_icon = meta.input_icon.unwrap_or(IconName::Folder);
                let mut shell = h_flex()
                    .h(px(36.))
                    .px(px(10.))
                    .gap(px(8.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(shell_bg)
                    .border_1()
                    .border_color(shell_border)
                    .items_center()
                    .child(icon_el(input_icon, 14., p.text_tertiary))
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
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(5.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(alpha_mul(p.hover, clear_hover))
                            .child(icon_el(IconName::X, 10., p.text_tertiary))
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
                                    .child(icon_el(IconName::CircleAlert, 12., p.danger)),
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
                                    .text_color(p.danger)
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
                .rounded(px(4.))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(p.text_secondary)
                .child(label.to_string())
        };
        // Enter 用项目图标而不是 Unicode 字符，避免不同系统字体把它渲染成小方点。
        let enter_keycap = div()
            .h(px(18.))
            .px(px(5.))
            .rounded(px(4.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(IconName::CornerDownLeft, 10., p.text_secondary));
        let hint = h_flex()
            .gap(px(6.))
            .items_center()
            .text_size(px(11.))
            .text_color(p.text_tertiary)
            .child(enter_keycap)
            .child(meta.confirm_label)
            .child(keycap("Esc"))
            .child(crate::i18n::t("取消"));

        let cancel = text_button(
            &p,
            cancel_key,
            TextButtonKind::Secondary,
            cancel_hover,
        )
        .cursor_pointer()
        .child(crate::i18n::t("取消"))
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target(cancel_key, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.cancel_dialog(cx);
        }));

        let confirm = text_button(
            &p,
            ok_key,
            if meta.danger {
                TextButtonKind::Danger
            } else {
                TextButtonKind::Primary
            },
            if can_confirm { ok_hover } else { 0. },
        )
        .opacity(if can_confirm { 1.0 } else { 0.38 })
        .child(meta.confirm_label)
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

        let footer = h_flex()
            .flex_shrink_0()
            .justify_between()
            .items_center()
            .px(px(18.))
            .py(px(11.))
            .bg(p.subtle)
            .border_t_1()
            .border_color(p.divider)
            .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)))
            .child(hint)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(cancel)
                    .child(confirm),
            );

        let shell = v_flex()
            .w(px(384.))
            .max_h(px((self.viewport_h - 32.0).max(180.0)))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .track_focus(&self.dialog_focus)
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

        // 顶部固定锚点 + 保留错误槽位：验证提示出现/消失时弹窗顶部与整体高度零跳变。
        let dialog_top = dialog_top_px(self.viewport_h);
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .bg(hsla(
                    0.,
                    0.,
                    0.,
                    if p.is_dark { 0.48 } else { 0.24 } * prog,
                ))
                .child(
                    crate::ui::shared::modal_shell::top_centered(dialog_top).child(shell),
                ),
        )
    }

    // ---------- 欢迎页 / 库切换 ----------

    /// 首次建库与切换库统一渲染悬浮卡片引导层；`can_cancel` 决定可关闭与切换文案。
    pub fn render_welcome(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.welcome.as_ref()?;
        Some(self.render_first_run_onboarding(cx))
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
                        .rounded(px(14.))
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
