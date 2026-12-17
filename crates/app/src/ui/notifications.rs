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
/// 撤销型 Toast 停留时长：删除类操作给足 8 秒找到「撤销」。
pub const TOAST_UNDO_TTL: Duration = Duration::from_secs(8);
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeAction {
    RetryRescan,
    OpenConnections,
    /// 打开「设置 → 浏览器扩展」，查看插件升级步骤与各浏览器版本。
    OpenExtension,
    /// 打开「设置 → 高级 → 视频下载引擎」，一键安装/导入视频引擎。
    OpenVideoSettings,
    /// 打开日志文件夹（失败类提示统一附带）。
    OpenLogFolder,
    /// 取消正在进行的批量导入（已导入的素材保留）。
    CancelImport,
    /// 主库删标已成功但外部关联清理失败：只重试清理外部关联，不再次删除主库标签。
    RetryTagCleanup {
        library_root: std::path::PathBuf,
        name: String,
        delete_id: u64,
    },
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
    /// 可撤销：操作已执行，给 8 秒撤销窗口。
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

    /// 撤销型 Toast：保留 8 秒供用户撤销。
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
                crate::i18n::t("正在后台导入"),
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

/// 方案 A：桌面端顶部「浏览器插件请求连接」温和确认条模型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairPrompt {
    pub request_id: String,
    pub title: String,
    pub body: String,
}

/// 浏览器标识 + 应用名 + 插件版本 → 顶部确认条文案。
pub(crate) fn pair_prompt_copy(
    browser: &str,
    app_name: &str,
    extension_version: Option<&str>,
) -> (String, String) {
    let browser = crate::extension_version::browser_label(browser);
    let title = crate::i18n::tf("{browser} 浏览器插件请求连接 {app_name}", &[("browser", format!("{}", browser)), ("app_name", format!("{}", app_name))]);
    let body = match extension_version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(version) => {
            crate::i18n::tf("插件 v{version} 请求连接；允许后自动记住本浏览器，以后直接剪藏。", &[("version", format!("{}", version))])
        }
        None => crate::i18n::t("允许后自动记住本浏览器，以后直接剪藏。").to_string(),
    };
    (title, body)
}

/// 由桥推送的请求快照构造确认条模型。
pub(crate) fn pair_prompt_from_info(
    info: &fullfold_bridge::PairRequestInfo,
    app_name: &str,
) -> PairPrompt {
    let (title, body) = pair_prompt_copy(
        &info.browser,
        app_name,
        info.extension_version.as_deref(),
    );
    PairPrompt {
        request_id: info.request_id.clone(),
        title,
        body,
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

mod render;

#[cfg(test)]
#[path = "../../tests/unit/ui_notifications_tests.rs"]
mod tests;
