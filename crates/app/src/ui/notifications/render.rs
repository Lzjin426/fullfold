//! Rendering for toast and notification layers.

use super::*;
use gpui_kit::prelude::FluentBuilder;

impl AppView {
    /// 按给定计时凭据安排确认条到点收起；旧代次计时器不得清理新请求。
    pub(crate) fn arm_pair_prompt_timer(
        &mut self,
        deadline: PairPromptDeadline,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(target_family = "wasm"))]
        {
            let wait = deadline.wait;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    if this
                        .pair_prompt_timer
                        .is_current(&deadline, this.pair_prompt.as_ref())
                    {
                        this.pair_prompt = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        #[cfg(target_family = "wasm")]
        let _ = (deadline, cx);
    }

    /// 允许配对的结果落地：成功才标记已连接并收起确认条；失败时若桥中仍是同一
    /// 待确认请求，按最新剩余时间重建可重试确认条，否则只收起同 ID 旧条。
    pub(crate) fn apply_pair_approve_result(
        &mut self,
        accept_id: &str,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) -> (bool, String) {
        let (approved, notice) = crate::ui::notifications::pair_approve_result(&result);
        let connected = if approved {
            true
        } else {
            self.pair_connected_now()
        };
        self.pair_connected = connected;
        self.pair_conn_at = None;
        if approved {
            if self
                .pair_prompt
                .as_ref()
                .is_some_and(|prompt| prompt.request_id == accept_id)
            {
                self.pair_prompt = None;
            }
        } else {
            let pending = self
                .bridge
                .as_ref()
                .and_then(|handle| handle.pending_pair_request());
            match crate::ui::notifications::pair_request_retry_pending(accept_id, pending.as_ref())
            {
                Some(pending) => {
                    let library_name = self.library_display_name();
                    let prompt =
                        crate::ui::notifications::pair_prompt_from_info(pending, &library_name);
                    let deadline = self.pair_prompt_timer.schedule(pending);
                    self.pair_prompt = Some(prompt);
                    self.arm_pair_prompt_timer(deadline, cx);
                }
                None => {
                    if self
                        .pair_prompt
                        .as_ref()
                        .is_some_and(|prompt| prompt.request_id == accept_id)
                    {
                        self.pair_prompt = None;
                    }
                }
            }
        }
        (approved, notice)
    }

    /// 拒绝配对的结果落地：成功收起同 ID 确认条；失败但同一请求仍待确认时
    /// 按最新剩余时间保留/重建确认条，已失效或被替代则收起旧条。
    pub(crate) fn apply_pair_reject_result(
        &mut self,
        reject_id: &str,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) -> (bool, String) {
        let rejected = result.is_ok();
        let notice = crate::ui::notifications::pair_reject_notice(&result);
        if rejected {
            if self
                .pair_prompt
                .as_ref()
                .is_some_and(|prompt| prompt.request_id == reject_id)
            {
                self.pair_prompt = None;
            }
        } else {
            let pending = self
                .bridge
                .as_ref()
                .and_then(|handle| handle.pending_pair_request());
            match crate::ui::notifications::pair_request_retry_pending(reject_id, pending.as_ref())
            {
                Some(pending) => {
                    let library_name = self.library_display_name();
                    let prompt =
                        crate::ui::notifications::pair_prompt_from_info(pending, &library_name);
                    let deadline = self.pair_prompt_timer.schedule(pending);
                    self.pair_prompt = Some(prompt);
                    self.arm_pair_prompt_timer(deadline, cx);
                }
                None => {
                    if self
                        .pair_prompt
                        .as_ref()
                        .is_some_and(|prompt| prompt.request_id == reject_id)
                    {
                        self.pair_prompt = None;
                    }
                }
            }
        }
        (rejected, notice)
    }

    /// 配对授权确认弹层是否作为独立模态呈现；扩展引导页内原位确认不叠层。
    pub(crate) fn pair_prompt_modal_open(&self) -> bool {
        self.pair_prompt.is_some() && !self.welcome_is_extension_guide()
            && self.modal.recapture_queue.is_empty()
            && self.video.lightbox.is_none()
            && self.modal.dialog.is_none()
    }

    /// 确认弹层按键：Esc 拒绝、Enter/Space 触发当前焦点按钮（默认拒绝）、
    /// Tab/左右切换焦点；其余按键全部吞掉，不穿透到图库快捷键。
    pub(crate) fn handle_pair_prompt_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = ev.keystroke.modifiers;
        if ev.is_held || mods.control || mods.platform || mods.alt {
            return;
        }
        let Some(prompt) = self.pair_prompt.clone() else {
            return;
        };
        match ev.keystroke.key.as_str() {
            "escape" => self.pair_prompt_reject(&prompt.request_id, window, cx),
            "tab" | "left" | "right" => {
                if let Some(current) = self.pair_prompt.as_mut() {
                    current.accept_focused = !current.accept_focused;
                }
                cx.notify();
            }
            "enter" | "return" | "space" => {
                if prompt.accept_focused {
                    self.pair_prompt_approve(&prompt.request_id, window, cx);
                } else {
                    self.pair_prompt_reject(&prompt.request_id, window, cx);
                }
            }
            _ => {}
        }
    }

    /// 拒绝配对：只调用现有桥接口并沿用同 ID / 失败按剩余时间重建的落地逻辑。
    pub(crate) fn pair_prompt_reject(
        &mut self,
        request_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = match &self.bridge {
            Some(handle) => handle.reject_pair_request(request_id),
            None => Err(crate::i18n::t("本地桥未启动").to_string()),
        };
        let (_rejected, notice) = self.apply_pair_reject_result(request_id, result, cx);
        self.show_notice(notice);
        self.restore_focus_after_pair_prompt(window, cx);
        cx.notify();
    }

    /// 允许配对：只调用现有桥接口并沿用批准失败可重试 / 收起旧条的真实结果。
    pub(crate) fn pair_prompt_approve(
        &mut self,
        request_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = match &self.bridge {
            Some(handle) => handle.approve_pair_request(request_id),
            None => Err(crate::i18n::t("本地桥未启动").to_string()),
        };
        let (_approved, notice) = self.apply_pair_approve_result(request_id, result, cx);
        self.show_notice(notice);
        self.restore_focus_after_pair_prompt(window, cx);
        cx.notify();
    }

    /// 确认弹层收起后把焦点还给主网格；若弹层仍开着（批准失败重建）则保留。
    fn restore_focus_after_pair_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pair_prompt_modal_open() && self.welcome.is_none() && self.modal.dialog.is_none() {
            self.grid_focus.focus(window, cx);
        }
    }

    /// 窗口根层的两层提示：顶部居中 Toast 与持久通知卡共用同一条中轴；配对请求为居中模态。
    pub fn render_notice_layers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let now = Instant::now();
        let mut out: Vec<AnyElement> = Vec::new();
        let vw = self.viewport_w;

        // 配对确认弹层在呈现期间接管键盘焦点；收起后只归还给主网格，
        // 不打断仍在打开的对话框或欢迎页。
        if self.pair_prompt_modal_open() {
            if !self.dialog_focus.is_focused(window) {
                self.dialog_focus.focus(window, cx);
            }
        } else if self.welcome.is_none()
            && self.modal.dialog.is_none()
            && self.dialog_focus.is_focused(window)
        {
            self.grid_focus.focus(window, cx);
        }

        // 扫描浮卡只跟随当前非 Apple 外部仓库的活跃扫描；切走/结束/撤挂后立即收起。
        if !self.quiet_scan_card_active()
            && self
                .notices
                .cards
                .iter()
                .any(|c| c.key == QUIET_SCAN_NOTICE_KEY)
        {
            self.notices.remove_quiet_scan();
        }

        // 没有通知卡时清空探针槽：卡片关闭后重新读状态必须得到 null。
        // 有卡片时不预清（矩形由本帧 prepaint 回填），避免渲染与落盘之间出现瞬时 null；
        // 例外是最新卡没有动作按钮——动作探针本帧不会挂载，留存旧矩形会给出过期状态。
        #[cfg(feature = "devtools")]
        let probe_owner = notice_probe_owner(&self.notices.cards);
        #[cfg(feature = "devtools")]
        match probe_owner {
            None => {
                self.devtools_hub.rects.notice_close.set(None);
                self.devtools_hub.rects.notice_action.set(None);
            }
            Some((_, false)) => self.devtools_hub.rects.notice_action.set(None),
            Some((_, true)) => {}
        }

        // 插件自动连接请求：居中的玻璃确认弹层（交代请求用途与真实目标库）。
        // 扩展引导卡片打开时，确认操作已在卡片内原位呈现，不重复叠加弹层。
        if self.pair_prompt_modal_open()
            && let Some(prompt) = self.pair_prompt.clone()
        {
            let card_w = 372.0_f32.min((vw - 32.0).max(260.0));
            let reject_hover = self.hover_value("pair-request:reject");
            let accept_hover = self.hover_value("pair-request:accept");
            let reject_focused = !prompt.accept_focused;
            let accept_focused = prompt.accept_focused;
            let reject_id = prompt.request_id.clone();
            let accept_id = prompt.request_id.clone();
            let accept_idle_border = text_button_style(&p, TextButtonKind::Primary, accept_hover).0;
            let reject_border = if reject_focused { p.accent } else { p.border };
            let accept_border = if accept_focused {
                p.accent
            } else {
                accept_idle_border
            };
            let reject_btn = text_button(
                &p,
                "pair-request:reject",
                TextButtonKind::Secondary,
                reject_hover,
            )
            .h(px(30.))
            .px(px(15.))
            .when(reject_focused, |b| b.border_2().border_color(reject_border))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .child(crate::i18n::t("拒绝"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("pair-request:reject", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pair_prompt_reject(&reject_id, window, cx);
            }));
            let accept_btn = text_button(
                &p,
                "pair-request:accept",
                TextButtonKind::Primary,
                accept_hover,
            )
            .h(px(30.))
            .px(px(15.))
            .when(accept_focused, |b| b.border_2().border_color(accept_border))
            .cursor_pointer()
            .child(crate::i18n::t("允许"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("pair-request:accept", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pair_prompt_approve(&accept_id, window, cx);
            }));
            let style = crate::ui::settings_modal::SettingsStyle::for_palette(p.is_dark);
            let card = v_flex()
                .w(px(card_w))
                .p(px(20.))
                .gap(px(8.))
                .rounded(px(RADIUS_DIALOG))
                .bg(style.modal_bg)
                .shadow(style.dialog_shadow.clone())
                .occlude()
                .track_focus(&self.dialog_focus)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.35))
                        .text_color(p.text)
                        .child(prompt.title.clone()),
                )
                .child(
                    crate::ui::settings_modal::group_surface(&style)
                        .py(px(crate::ui::metrics::SPACE_12))
                        .text_size(px(12.5))
                        .line_height(relative(1.55))
                        .text_color(p.text_secondary)
                        .child(prompt.body.clone()),
                )
                .child(
                    h_flex()
                        .w_full()
                        .pt(px(8.))
                        .gap(px(8.))
                        .justify_end()
                        .child(reject_btn)
                        .child(accept_btn),
                );
            let scrim = hsla(
                0.,
                0.,
                0.,
                crate::ui::shared::modal_shell::scrim_alpha(p.is_dark),
            );
            let layer = crate::ui::shared::modal_shell::frame()
                .id("pair-request-layer")
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(crate::ui::shared::modal_shell::backdrop(scrim))
                .child(crate::ui::shared::modal_shell::centered().child(card));
            out.push(layer.into_any_element());
        }

        if let Some(toast) = self.notices.toast.clone() {
            let alpha = if cx.reduce_motion() || !crate::motion::ui_motion_enabled() { 1. } else { toast.alpha(now) };
            if alpha > 0.001 {
                let undo = toast.kind == ToastKind::Undo;
                let resolved = toast.kind == ToastKind::Resolved;
                let text_len = toast.text.chars().count() as f32 * 13.0;
                let w = (text_len + if undo { 118.0 } else { 74.0 })
                    .clamp(176.0, 440.0)
                    .min((vw - 32.0).max(160.0));
                let left = ((vw - w) * 0.5).max(8.0);
                let ok_tint = if p.is_dark {
                    crate::palette::with_alpha(0x4ADE80, 1.0)
                } else {
                    crate::palette::with_alpha(0x16A34A, 1.0)
                };
                let (icon, tint) = match (toast.kind, toast.tone) {
                    (ToastKind::Undo, _) => (IconName::RotateCcw, p.accent),
                    (_, Tone::Danger) => (IconName::CircleAlert, p.danger),
                    (_, Tone::Success) => (IconName::CircleCheck, ok_tint),
                    _ => (IconName::Info, p.text_secondary),
                };
                let tile_bg = match (toast.kind, toast.tone) {
                    (ToastKind::Undo, _) => p.accent_soft,
                    (_, Tone::Danger) => alpha_mul(p.danger, 0.12),
                    (_, Tone::Success) => alpha_mul(ok_tint, 0.12),
                    _ => p.subtle,
                };
                let mut toast_el = h_flex()
                    .id("toast:root")
                    .absolute()
                    .top(px(toast_stack_top(
                        self.viewport_h,
                        self.window_controls.settings_tab.is_some(),
                    )))
                    .left(px(left))
                    .w(px(w))
                    .h(px(TOAST_H))
                    .px(px(8.))
                    .gap(px(8.))
                    .rounded(px(RADIUS_TOAST))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .shadow(popup_shadow(p.is_dark))
                    .occlude()
                    .items_center()
                    .opacity(alpha)
                    .mt(px(-crate::motion::OVERLAY_SHIFT_PX * (1.0 - alpha)))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.notices.toast_hover(*hovered, Instant::now());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(RADIUS_CONTROL))
                            .bg(tile_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(icon, 14., tint)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(toast.text.clone()),
                    );
                if undo && toast.undo_pending {
                    toast_el = toast_el.child(
                        div()
                            .h(px(24.))
                            .px(px(2.))
                            .flex()
                            .items_center()
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("正在恢复…")),
                    );
                } else if undo {
                    let undo_hover = self.hover_value("notice:toast:undo");
                    toast_el = toast_el.child(
                        text_button(
                            &p,
                            "notice:toast:undo",
                            TextButtonKind::AccentSoft,
                            undo_hover,
                        )
                        .h(px(28.))
                        .px(px(10.))
                        .cursor_pointer()
                        .child(crate::i18n::t("撤销"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("notice:toast:undo", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.undo_from_toast(cx);
                            },
                        )),
                    );
                } else if resolved {
                    toast_el = toast_el.child(
                        div()
                            .h(px(24.))
                            .px(px(2.))
                            .flex()
                            .items_center()
                            .child(icon_el(IconName::Check, 13., p.accent)),
                    );
                }
                out.push(toast_el.into_any_element());
            }
        }

        if !self.notices.cards.is_empty() {
            let notice_top =
                notice_stack_top(self.viewport_h, self.window_controls.settings_tab.is_some());
            let mut stack = v_flex()
                .absolute()
                .top(px(notice_top))
                // Toast 与持久通知卡共用窗口中轴，避免同一类反馈在左右两处跳动。
                .left(px(((vw - NOTICE_W) * 0.5).max(8.)))
                .w(px(NOTICE_W))
                .gap(px(8.));
            for card in self.notices.cards.iter().take(NOTICE_MAX).cloned() {
                if card.key == QUIET_SCAN_NOTICE_KEY {
                    if let Some(el) =
                        super::quiet_scan::render_quiet_scan_card(self, &card, now, cx)
                    {
                        stack = stack.child(el);
                    }
                    continue;
                }
                if card.key == crate::state::crash::CRASH_NOTICE_KEY {
                    if let Some(el) = super::crash::render_crash_notice_card(self, &card, now, cx) {
                        stack = stack.child(el);
                    }
                    continue;
                }
                let age = now.saturating_duration_since(card.shown_at).as_secs_f32();
                let enter = super::notice_enter(age, cx.reduce_motion());
                let ok_tint = if p.is_dark {
                    crate::palette::with_alpha(0x4ADE80, 1.0)
                } else {
                    crate::palette::with_alpha(0x16A34A, 1.0)
                };
                let (icon, tint, tile_bg, border_color) = match card.tone {
                    Tone::Danger => (
                        IconName::CircleAlert,
                        p.danger,
                        alpha_mul(p.danger, 0.12),
                        mix(p.border, p.danger, 0.20),
                    ),
                    Tone::Success => (
                        IconName::CircleCheck,
                        ok_tint,
                        alpha_mul(ok_tint, 0.12),
                        p.border,
                    ),
                    Tone::Neutral => (IconName::Info, p.text_secondary, p.subtle, p.border),
                };
                let action_label = match card.action.as_ref() {
                    Some(NoticeAction::RetryRescan) => Some(crate::i18n::t("重试扫描")),
                    Some(NoticeAction::OpenConnections) => Some(crate::i18n::t("连接设置")),
                    Some(NoticeAction::OpenExtension) => Some(crate::i18n::t("插件设置")),
                    Some(NoticeAction::OpenVideoSettings) => Some(crate::i18n::t("一键去安装")),
                    Some(NoticeAction::OpenLogFolder) => Some(crate::i18n::t("打开日志文件夹")),
                    Some(NoticeAction::CancelImport) => Some(crate::i18n::t("取消导入")),
                    Some(NoticeAction::RetryTagCleanup { .. }) => Some(crate::i18n::t("重试清理")),
                    Some(NoticeAction::LocateGalleryItem { .. }) => {
                        Some(crate::i18n::t("在图库中查看"))
                    }
                    Some(NoticeAction::RetryExit) => Some(crate::i18n::t("重试退出")),
                    Some(NoticeAction::RetryTagBatch { .. }) => {
                        Some(crate::i18n::t("重试标签修改"))
                    }
                    Some(NoticeAction::RetryExternalTagBatch { .. }) => {
                        Some(crate::i18n::t("重试标签修改"))
                    }
                    Some(NoticeAction::RetryFolderUndo { .. }) => {
                        Some(crate::i18n::t("重试撤回文件夹"))
                    }
                    None => None,
                };
                let card_id = card.id;
                let action = card.action.clone();
                let mut close_button = div()
                    .id(("notice-close", card_id))
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(RADIUS_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    // 探针是绝对定位画布：按钮自身必须是定位祖先，否则量到的是
                    // 整摞通知卡而不是这个 24×24 按钮（E2E 点击会点偏）。
                    .relative()
                    .hover(|s| s.bg(p.hover))
                    .child(icon_el(IconName::X, 12., p.text_tertiary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.notices.remove_card_id(card_id);
                        // 关闭也是一次界面状态变化：让 devtools 状态文件立刻反映
                        // 「卡片已消失、矩形探针为空」，E2E 才能拿到关闭后状态。
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }));
                #[cfg(feature = "devtools")]
                if probe_owner.is_some_and(|(id, _)| id == card_id) {
                    close_button = close_button.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.notice_close.clone(),
                    ));
                }
                let mut card_el = v_flex()
                    .id(("notice-card", card_id))
                    .w_full()
                    .p(px(12.))
                    .gap(px(6.))
                    .rounded(px(RADIUS_NOTIFICATION))
                    .bg(p.raised)
                    .border_1()
                    .border_color(border_color)
                    .shadow(popup_shadow(p.is_dark))
                    .occlude()
                    .opacity(enter)
                    .mt(px(-6.0 * (1.0 - enter)))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                div()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .rounded(px(RADIUS_CONTROL))
                                    .bg(tile_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon_el(icon, 14., tint)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .text_ellipsis()
                                    .child(card.title.clone()),
                            )
                            .child(close_button),
                    )
                    .child(
                        div()
                            .pl(px(32.))
                            .text_size(px(12.))
                            .line_height(relative(1.4))
                            .text_color(p.text_secondary)
                            .child(card.body.clone()),
                    );
                if let Some(label) = action_label {
                    let action_key = format!("notice:action:{card_id}");
                    let action_hover = self.hover_value(&action_key);
                    let mut action_button =
                        text_button(&p, &action_key, TextButtonKind::AccentSoft, action_hover)
                            .h(px(26.))
                            .px(px(10.))
                            .cursor_pointer()
                            // 同关闭按钮：动作探针按按钮自身矩形回填，E2E 才能点准。
                            .relative()
                            .child(label)
                            .on_hover(cx.listener({
                                let key = action_key.clone();
                                move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                // 取消导入是「进行中」的原地动作：卡片要留到后台确认完成。
                                if matches!(action.as_ref(), Some(NoticeAction::CancelImport)) {
                                    this.cancel_import(cx);
                                    return;
                                }
                                this.notices.remove_card_id(card_id);
                                #[cfg(feature = "devtools")]
                                {
                                    this.dev_dirty = true;
                                }
                                match action.clone() {
                                    Some(NoticeAction::RetryRescan) => {
                                        this.bg.send(Job::Rescan);
                                        this.show_notice(
                                            crate::i18n::t("正在重新扫描储存库…").into(),
                                        );
                                    }
                                    Some(NoticeAction::OpenConnections) => {
                                        this.open_settings(SettingsTab::Connections, cx);
                                    }
                                    Some(NoticeAction::OpenExtension) => {
                                        this.open_settings(SettingsTab::Extension, cx);
                                    }
                                    Some(NoticeAction::OpenVideoSettings) => {
                                        this.open_settings(SettingsTab::Advanced, cx);
                                    }
                                    Some(NoticeAction::OpenLogFolder) => {
                                        this.open_log_folder(cx);
                                    }
                                    Some(NoticeAction::RetryTagCleanup {
                                        library_root,
                                        name,
                                        delete_id,
                                    }) => {
                                        this.retry_tag_cleanup_action(
                                            library_root,
                                            name,
                                            delete_id,
                                        );
                                    }
                                    Some(NoticeAction::LocateGalleryItem {
                                        library_root,
                                        item_id,
                                    }) => {
                                        this.locate_saved_gallery_item(library_root, item_id, cx);
                                    }
                                    Some(NoticeAction::RetryExit) => {
                                        this.retry_exit_from_notice(window, cx);
                                    }
                                    Some(NoticeAction::RetryTagBatch {
                                        batch_id,
                                        library_root,
                                    }) => {
                                        this.retry_failed_tag_batch(batch_id, library_root, cx);
                                    }
                                    Some(NoticeAction::RetryExternalTagBatch {
                                        batch_id,
                                        library_root,
                                    }) => {
                                        this.retry_failed_external_tag_batch(
                                            batch_id,
                                            library_root,
                                            cx,
                                        );
                                    }
                                    Some(NoticeAction::RetryFolderUndo {
                                        id,
                                        name,
                                        library_root,
                                    }) => {
                                        this.retry_folder_undo(id, name, library_root, cx);
                                    }
                                    Some(NoticeAction::CancelImport) | None => {}
                                }
                                cx.notify();
                            }));
                    #[cfg(feature = "devtools")]
                    if probe_owner.is_some_and(|(id, has_action)| id == card_id && has_action) {
                        action_button = action_button.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.notice_action.clone(),
                        ));
                    }
                    card_el = card_el.child(h_flex().justify_end().pt(px(2.)).child(action_button));
                }
                stack = stack.child(card_el);
            }
            stack = stack.child(crate::ui::shared::tile_rects::tile_rect_probe(
                &self.navigation.tile_rects, "notice:stack".into(),
            ));
            out.push(stack.into_any_element());
        }

        if let Some(prompt) = self.render_clipboard_prompt(cx) {
            out.push(prompt);
        }

        out
    }
}
