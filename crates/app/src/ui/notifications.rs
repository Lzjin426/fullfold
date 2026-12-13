//! 016 · 桌面端提示分级。
//!
//! 两层提示，语义清晰：
//! - **顶部居中极简 Toast**：回答用户刚做的事。状态型 3s 自动淡出；可撤销
//!   操作停留 5s 并带「撤销」，撤销后原地变为「已恢复」再停留 1.5s。
//! - **右上角持久通知卡**：用户没料到的异常 / 不可忽略的反馈 / 大批量后台
//!   导入进度。绝不自动消失，保留关闭按钮与可选动作，最多叠 3 条。
//!
//! 本模块上半部分是纯数据模型（可单测），下半部分是 GPUI 渲染层。

use crate::bg::Job;
use crate::palette::{
    alpha_mul, mix, RADIUS_CONTROL, RADIUS_NOTIFICATION, RADIUS_TOAST,
};
use crate::ui::settings_modal::SettingsTab;
use crate::ui::widgets::{
    icon_el, popup_shadow, text_button, TextButtonKind,
};
use crate::AppView;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::time::Duration;
use web_time::Instant;

/// 状态型 Toast 停留时长。
pub const TOAST_STATUS_TTL: Duration = Duration::from_secs(3);
/// 撤销型 Toast 停留时长。
pub const TOAST_UNDO_TTL: Duration = Duration::from_secs(5);
/// 撤销成功后的结果文案停留时长。
pub const TOAST_RESOLVED_TTL: Duration = Duration::from_millis(1500);
/// 持久通知最多同时展示条数。
pub const NOTICE_MAX: usize = 3;
pub const TOAST_TOP: f32 = 6.0;
pub const TOAST_H: f32 = 40.0;
pub const NOTICE_TOP: f32 = 60.0;
pub const NOTICE_W: f32 = 336.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Success,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Status,
    Undo,
    Resolved,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub tone: Tone,
    pub shown_at: Instant,
    pub expires_at: Option<Instant>,
    /// 悬停暂停时保留的剩余时间。
    remaining: Duration,
}

impl Toast {
    fn new(text: String, kind: ToastKind, tone: Tone, ttl: Duration, now: Instant) -> Self {
        Self {
            text,
            kind,
            tone,
            shown_at: now,
            expires_at: Some(now + ttl),
            remaining: ttl,
        }
    }

    /// 指针进入 Toast：暂停自动消失，已过时间不再计入。
    pub fn hover(&mut self, now: Instant) {
        if let Some(at) = self.expires_at.take() {
            self.remaining = at.saturating_duration_since(now);
        }
    }

    /// 指针离开 Toast：从剩余时间继续倒计时。
    pub fn unhover(&mut self, now: Instant) {
        if self.expires_at.is_none() {
            self.expires_at = Some(now + self.remaining);
        }
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        self.expires_at.is_some_and(|at| now >= at)
    }

    /// 入场 140ms 淡入、离场约 200ms 淡出。
    pub fn alpha(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.shown_at);
        let enter = (elapsed.as_secs_f32() / 0.14).clamp(0.0, 1.0);
        let leave = self
            .expires_at
            .map(|at| {
                let left = at.saturating_duration_since(now).as_secs_f32();
                (left / 0.20).clamp(0.0, 1.0)
            })
            .unwrap_or(1.0);
        enter.min(leave)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeAction {
    RetryRescan,
    OpenConnections,
    /// 打开「设置 → 浏览器扩展」，查看插件升级步骤与各浏览器版本。
    OpenExtension,
}

#[derive(Debug, Clone)]
pub struct NoticeCard {
    pub id: u64,
    pub key: String,
    pub title: String,
    pub body: String,
    pub tone: Tone,
    pub action: Option<NoticeAction>,
    pub shown_at: Instant,
}

#[derive(Debug, Clone)]
pub enum NoticeRequest {
    /// 状态型：已完成，无需动作。
    Status(String),
    /// 可撤销：操作已执行，给 5 秒撤销窗口。
    Undo(String),
    /// 持久通知：重要异常 / 不可忽略反馈。
    Important {
        key: String,
        title: String,
        body: String,
        tone: Tone,
        action: Option<NoticeAction>,
    },
}

#[derive(Debug, Default)]
pub struct NoticeCenter {
    pub toast: Option<Toast>,
    /// 最新的在前。
    pub cards: Vec<NoticeCard>,
    next_id: u64,
}

impl NoticeCenter {
    pub fn new() -> Self {
        Self::default()
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// 单一入口：按请求类型路由到 Toast 或持久通知。
    pub fn apply(&mut self, req: NoticeRequest, now: Instant) {
        match req {
            NoticeRequest::Status(text) => self.push_status(text, now),
            NoticeRequest::Undo(text) => self.push_undo(text, now),
            NoticeRequest::Important {
                key,
                title,
                body,
                tone,
                action,
            } => {
                self.push_card(key, title, body, tone, action, now);
            }
        }
    }

    /// 状态型 Toast：替换当前 Toast（同一时刻只显示一条）。
    pub fn push_status(&mut self, text: String, now: Instant) {
        self.toast = Some(Toast::new(
            text,
            ToastKind::Status,
            Tone::Success,
            TOAST_STATUS_TTL,
            now,
        ));
    }

    /// 撤销型 Toast：保留 5 秒供用户撤销。
    pub fn push_undo(&mut self, text: String, now: Instant) {
        self.toast = Some(Toast::new(
            text,
            ToastKind::Undo,
            Tone::Neutral,
            TOAST_UNDO_TTL,
            now,
        ));
    }

    /// 撤销成功：原地改写为「已恢复」，停留 1.5 秒。
    /// 返回是否确实处于可撤销状态（重复点击/已过期时不改写）。
    pub fn resolve_undo(&mut self, text: impl Into<String>, now: Instant) -> bool {
        let Some(toast) = &mut self.toast else {
            return false;
        };
        if toast.kind != ToastKind::Undo || toast.is_expired(now) {
            return false;
        }
        toast.text = text.into();
        toast.kind = ToastKind::Resolved;
        toast.tone = Tone::Success;
        toast.shown_at = now;
        toast.expires_at = Some(now + TOAST_RESOLVED_TTL);
        toast.remaining = TOAST_RESOLVED_TTL;
        true
    }

    /// 持久通知：按 key 去重（同 key 更新内容并置顶），最多 3 条。
    pub fn push_card(
        &mut self,
        key: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        tone: Tone,
        action: Option<NoticeAction>,
        now: Instant,
    ) -> u64 {
        let key = key.into();
        let title = title.into();
        let body = body.into();
        if let Some(ix) = self.cards.iter().position(|c| c.key == key) {
            let mut card = self.cards.remove(ix);
            card.title = title;
            card.body = body;
            card.tone = tone;
            card.action = action;
            card.shown_at = now;
            let id = card.id;
            self.cards.insert(0, card);
            return id;
        }
        let id = self.id();
        self.cards.insert(
            0,
            NoticeCard {
                id,
                key,
                title,
                body,
                tone,
                action,
                shown_at: now,
            },
        );
        self.cards.truncate(NOTICE_MAX);
        id
    }

    /// 后台进度等原地更新：不存在时创建。
    pub fn update_card(&mut self, key: &str, body: impl Into<String>, now: Instant) {
        if let Some(ix) = self.cards.iter().position(|c| c.key == key) {
            let mut card = self.cards.remove(ix);
            card.body = body.into();
            self.cards.insert(0, card);
        } else {
            self.push_card(
                key,
                "正在后台导入",
                body.into(),
                Tone::Neutral,
                None,
                now,
            );
        }
    }

    pub fn remove_card(&mut self, key: &str) {
        self.cards.retain(|c| c.key != key);
    }

    pub fn remove_card_id(&mut self, id: u64) {
        self.cards.retain(|c| c.id != id);
    }

    /// 帧时钟：清理到期 Toast，并返回是否还需要继续重绘。
    ///
    /// - 倒计时中的 Toast 需要逐帧更新剩余时间和离场淡出；
    /// - 悬停暂停的 Toast 在入场动画（140ms）结束后可以停帧，不空转；
    /// - 新通知卡入场（220ms）需要驱动淡入，播完立即停帧。
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut toast_active = false;
        if let Some(toast) = &self.toast {
            if toast.is_expired(now) {
                self.toast = None;
            } else if toast.expires_at.is_some() {
                toast_active = true;
            } else {
                // 悬停暂停：只在入场淡入阶段需要帧。
                toast_active = now.saturating_duration_since(toast.shown_at)
                    < Duration::from_millis(140);
            }
        }
        let cards_entering = self.cards.iter().take(NOTICE_MAX).any(|card| {
            now.saturating_duration_since(card.shown_at) < Duration::from_millis(220)
        });
        toast_active || cards_entering
    }

    /// 当前是否有一条可撤销 Toast 正在展示。撤销数据严格跟随它的生命周期，
    /// 不使用独立的墙钟，避免悬停暂停后撤销按钮变成死按钮。
    pub fn undo_active(&self) -> bool {
        self.toast
            .as_ref()
            .is_some_and(|toast| toast.kind == ToastKind::Undo)
    }

    pub fn toast_hover(&mut self, hovered: bool, now: Instant) {
        if let Some(toast) = &mut self.toast {
            if hovered {
                toast.hover(now);
            } else {
                toast.unhover(now);
            }
        }
    }
}

// ---------- 渲染层 ----------

/// 哪张通知卡承载矩形探针：最上面（最新）的一张，与 key 无关。
///
/// 旧实现只给 `extension-update` 卡挂探针，快捷键冲突 / 桥失败等其他通知在
/// 真实点击 E2E 里取不到关闭按钮矩形（读状态得到 null）。现在统一由最新卡
/// 承载，返回 `(卡片 id, 该卡是否带动作按钮)`；没有卡片时探针必须为空。
pub(crate) fn notice_probe_owner(cards: &[NoticeCard]) -> Option<(u64, bool)> {
    cards.first().map(|card| (card.id, card.action.is_some()))
}

impl AppView {
    /// 窗口根层的两层提示：顶部居中 Toast + 右上角持久通知卡。
    pub fn render_notice_layers(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let now = Instant::now();
        let mut out: Vec<AnyElement> = Vec::new();
        let vw = self.viewport_w;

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

        if let Some(toast) = self.notices.toast.clone() {
            let alpha = toast.alpha(now);
            if alpha > 0.001 {
                let undo = toast.kind == ToastKind::Undo;
                let resolved = toast.kind == ToastKind::Resolved;
                let text_len = toast.text.chars().count() as f32 * 13.0;
                let w = (text_len + if undo { 118.0 } else { 74.0 })
                    .clamp(176.0, 440.0)
                    .min((vw - 32.0).max(160.0));
                let left = ((vw - w) * 0.5).max(8.0);
                let (icon, tint) = match (toast.kind, toast.tone) {
                    (ToastKind::Undo, _) => (IconName::RotateCcw, p.accent),
                    (_, Tone::Danger) => (IconName::CircleAlert, p.danger),
                    (_, Tone::Success) => (IconName::CircleCheck, p.accent),
                    _ => (IconName::Info, p.text_secondary),
                };
                let tile_bg = match toast.tone {
                    Tone::Danger => alpha_mul(p.danger, 0.12),
                    _ => p.accent_soft,
                };
                let mut toast_el = h_flex()
                    .id("toast:root")
                    .absolute()
                    .top(px(TOAST_TOP))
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
                    .mt(px(6.0 * (1.0 - alpha)))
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
                if undo {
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
                        .child("撤销")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "notice:toast:undo",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.undo_from_toast(cx);
                        })),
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
            let mut stack = v_flex()
                .absolute()
                .top(px(NOTICE_TOP))
                .right(px(16.))
                .w(px(NOTICE_W))
                .gap(px(8.));
            for card in self.notices.cards.iter().take(NOTICE_MAX).cloned() {
                let age = now.saturating_duration_since(card.shown_at).as_secs_f32();
                let enter = (age / 0.20).clamp(0.0, 1.0);
                let (icon, tint, tile_bg) = match card.tone {
                    Tone::Danger => (
                        IconName::CircleAlert,
                        p.danger,
                        alpha_mul(p.danger, 0.12),
                    ),
                    Tone::Success => (IconName::CircleCheck, p.accent, p.accent_soft),
                    Tone::Neutral => (IconName::Info, p.accent, p.accent_soft),
                };
                let action_label = match card.action {
                    Some(NoticeAction::RetryRescan) => Some("重试扫描"),
                    Some(NoticeAction::OpenConnections) => Some("连接设置"),
                    Some(NoticeAction::OpenExtension) => Some("插件设置"),
                    None => None,
                };
                let card_id = card.id;
                let action = card.action;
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
                    .border_color(mix(p.border, tint, 0.18))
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
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.notices.remove_card_id(card_id);
                                #[cfg(feature = "devtools")]
                                {
                                    this.dev_dirty = true;
                                }
                                match action {
                                    Some(NoticeAction::RetryRescan) => {
                                        this.bg.send(Job::Rescan);
                                        this.show_notice("正在重新扫描图库…".into());
                                    }
                                    Some(NoticeAction::OpenConnections) => {
                                        this.open_settings(SettingsTab::Connections, cx);
                                    }
                                    Some(NoticeAction::OpenExtension) => {
                                        this.open_settings(SettingsTab::Extension, cx);
                                    }
                                    None => {}
                                }
                                cx.notify();
                            }));
                    #[cfg(feature = "devtools")]
                    if probe_owner.is_some_and(|(id, has_action)| id == card_id && has_action) {
                        action_button = action_button.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.notice_action.clone(),
                        ));
                    }
                    card_el = card_el.child(
                        h_flex().justify_end().pt(px(2.)).child(action_button),
                    );
                }
                stack = stack.child(card_el);
            }
            out.push(stack.into_any_element());
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[::core::prelude::v1::test]
    fn status_route_uses_three_second_toast() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.apply(NoticeRequest::Status("Link copied".into()), t0);
        assert_eq!(nc.toast.as_ref().unwrap().kind, ToastKind::Status);
        assert!(nc.tick(at(t0, 2999)));
        assert!(!nc.toast.as_ref().unwrap().is_expired(at(t0, 2999)));
        assert!(nc.toast.as_ref().unwrap().is_expired(at(t0, 3000)));
        assert!(!nc.tick(at(t0, 3000)));
        assert!(nc.toast.is_none());
    }

    #[::core::prelude::v1::test]
    fn undo_route_uses_five_second_toast_and_resolves_in_place() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.apply(NoticeRequest::Undo("已将 2 项移入回收站".into()), t0);
        assert_eq!(nc.toast.as_ref().unwrap().kind, ToastKind::Undo);
        assert!(!nc.toast.as_ref().unwrap().is_expired(at(t0, 4999)));

        assert!(nc.resolve_undo("已恢复", at(t0, 1200)));
        let toast = nc.toast.as_ref().unwrap();
        assert_eq!(toast.kind, ToastKind::Resolved);
        assert_eq!(toast.text, "已恢复");
        assert!(!toast.is_expired(at(t0, 2699)));
        assert!(toast.is_expired(at(t0, 2700)));

        // 已恢复后再次点击不会重复改写。
        assert!(!nc.resolve_undo("已恢复", at(t0, 1400)));
    }

    #[::core::prelude::v1::test]
    fn important_route_creates_persistent_card_not_toast() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.apply(
            NoticeRequest::Important {
                key: "hotkey".into(),
                title: "全局捕获快捷键被占用".into(),
                body: "Ctrl+Alt+V 已被其他应用占用".into(),
                tone: Tone::Danger,
                action: None,
            },
            t0,
        );
        assert!(nc.toast.is_none());
        assert_eq!(nc.cards.len(), 1);
        assert_eq!(nc.cards[0].key, "hotkey");
        // 通知永不自动消失。
        assert!(!nc.tick(at(t0, 60_000)));
        assert_eq!(nc.cards.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn cards_dedupe_by_key_and_move_to_front() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.push_card("a", "A", "one", Tone::Neutral, None, t0);
        nc.push_card("b", "B", "two", Tone::Neutral, None, at(t0, 10));
        nc.push_card("a", "A2", "updated", Tone::Danger, None, at(t0, 20));
        assert_eq!(nc.cards.len(), 2);
        assert_eq!(nc.cards[0].key, "a");
        assert_eq!(nc.cards[0].body, "updated");
        assert_eq!(nc.cards[0].tone, Tone::Danger);
    }

    #[::core::prelude::v1::test]
    fn cards_cap_at_three_and_keep_newest() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        for (i, key) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            nc.push_card(
                *key,
                format!("T{i}"),
                "body",
                Tone::Neutral,
                None,
                at(t0, i as u64),
            );
        }
        assert_eq!(nc.cards.len(), NOTICE_MAX);
        assert_eq!(
            nc.cards.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(),
            vec!["e", "d", "c"]
        );
    }

    #[::core::prelude::v1::test]
    fn hover_pauses_toast_countdown() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.push_status("done".into(), t0);
        nc.toast_hover(true, at(t0, 2000));
        let toast = nc.toast.as_ref().unwrap();
        assert!(toast.expires_at.is_none());
        // 悬停 10 秒也不消失；入场结束后不再需要满帧。
        assert!(!nc.tick(at(t0, 12_000)));
        assert!(nc.toast.is_some());
        nc.toast_hover(false, at(t0, 12_000));
        let toast = nc.toast.as_ref().unwrap();
        assert!(!toast.is_expired(at(t0, 12_999)));
        assert!(toast.is_expired(at(t0, 13_000)));
    }

    #[::core::prelude::v1::test]
    fn tick_drives_card_entrance_then_stops() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.push_card("hotkey", "Hotkey", "body", Tone::Danger, None, t0);
        assert!(nc.tick(at(t0, 60)), "入场阶段需要帧");
        assert!(nc.tick(at(t0, 219)), "220ms 内仍需驱动淡入");
        assert!(!nc.tick(at(t0, 221)), "淡入结束后应停帧");
        assert!(!nc.tick(at(t0, 5_000)), "静止通知卡不空转");
        assert_eq!(nc.cards.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn hover_paused_toast_stops_frames_after_entrance() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.push_status("done".into(), t0);
        nc.toast_hover(true, at(t0, 200));
        assert!(!nc.tick(at(t0, 200)), "入场已完成且悬停暂停时不再满帧");

        let mut fresh = NoticeCenter::new();
        fresh.push_status("done".into(), t0);
        fresh.toast_hover(true, t0);
        assert!(fresh.tick(at(t0, 100)), "入场未完成时仍需帧");
    }

    #[::core::prelude::v1::test]
    fn undo_active_tracks_undo_toast_lifetime() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.push_undo("trash".into(), t0);
        assert!(nc.undo_active());
        // 悬停暂停超过 8 秒：Toast 与撤销数据都仍然有效。
        nc.toast_hover(true, at(t0, 1_000));
        assert!(nc.undo_active());
        assert!(!nc.tick(at(t0, 9_000)));
        assert!(nc.undo_active());
        // 被新的状态 Toast 覆盖后，撤销自然失效。
        nc.push_status("copied".into(), at(t0, 10_000));
        assert!(!nc.undo_active());
    }

    #[::core::prelude::v1::test]
    fn progress_card_updates_in_place() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.update_card("import", "已完成 3 / 20", at(t0, 0));
        nc.update_card("import", "已完成 9 / 20", at(t0, 50));
        assert_eq!(nc.cards.len(), 1);
        assert_eq!(nc.cards[0].body, "已完成 9 / 20");
        nc.remove_card("import");
        assert!(nc.cards.is_empty());
    }

    #[::core::prelude::v1::test]
    fn notice_probe_follows_newest_card_of_any_key() {
        let t0 = Instant::now();

        // 没有卡片：探针必须为空（关闭后回读 null 的数据依据）。
        let empty = NoticeCenter::new();
        assert_eq!(notice_probe_owner(&empty.cards), None);

        // 回归：旧实现只认 extension-update；快捷键冲突等任意 key 也必须可被探针取到。
        let mut nc = NoticeCenter::new();
        let hotkey = nc.push_card("hotkey", "快捷键冲突", "body", Tone::Danger, None, t0);
        assert_eq!(
            notice_probe_owner(&nc.cards),
            Some((hotkey, false)),
            "非 extension-update 卡同样要承载关闭探针"
        );

        // 带动作按钮的卡要同时报告 has_action（动作探针的挂载依据）。
        let mut action = NoticeCenter::new();
        let id = action.push_card(
            "extension-update",
            "插件更新",
            "body",
            Tone::Neutral,
            Some(NoticeAction::OpenExtension),
            t0,
        );
        assert_eq!(notice_probe_owner(&action.cards), Some((id, true)));

        // 多张卡：探针跟随最新一张；关闭后改挂下一张，全部关闭后回到空。
        let mut stack = NoticeCenter::new();
        let older = stack.push_card("a", "A", "one", Tone::Neutral, None, t0);
        let newer = stack.push_card("b", "B", "two", Tone::Neutral, None, at(t0, 1));
        assert_eq!(notice_probe_owner(&stack.cards), Some((newer, false)));
        stack.remove_card_id(newer);
        assert_eq!(notice_probe_owner(&stack.cards), Some((older, false)));
        stack.remove_card_id(older);
        assert_eq!(notice_probe_owner(&stack.cards), None, "关闭后探针必须为空");
    }
}
