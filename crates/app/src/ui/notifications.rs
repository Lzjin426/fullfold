//! 016 · 桌面端提示分级。
//!
//! 两层提示，语义清晰：
//! - **底部居中极简 Toast**：回答用户刚做的事。状态型 3s 自动淡出；可撤销
//!   操作停留 5s 并带「撤销」，撤销后原地变为「已恢复」再停留 1.5s。
//! - **右上角持久通知卡**：用户没料到的异常 / 不可忽略的反馈 / 大批量后台
//!   导入进度。绝不自动消失，保留关闭按钮与可选动作，最多叠 3 条。
//!
//! 本模块上半部分是纯数据模型（可单测），下半部分是 GPUI 渲染层。

use crate::AppView;
use crate::bg::Job;
use crate::palette::{
    RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_NOTIFICATION, RADIUS_TOAST, alpha_mul, mix,
};
use crate::ui::settings_modal::SettingsTab;
use crate::ui::widgets::{TextButtonKind, icon_el, popup_shadow, text_button, text_button_style};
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
pub const TOAST_H: f32 = 40.0;
pub(super) fn notice_enter(age: f32, reduced: bool) -> f32 {
    if reduced || !crate::motion::ui_motion_enabled() { 1. } else { (age / 0.20).clamp(0., 1.) }
}
pub const NOTICE_TOP: f32 = 60.0;
pub const NOTICE_W: f32 = 336.0;
pub const TOAST_BOTTOM_GUTTER: f32 = 16.0;
pub const TOAST_BOTTOM_RESERVED: f32 = 56.0;
/// 外部仓库扫描进度浮卡：仅以通知卡占位承载「是否存在 / 被用户收起」，内容读实时扫描状态。
pub(crate) const QUIET_SCAN_NOTICE_KEY: &str = "quiet-scan";

/// 普通 Toast 固定在窗口底部中轴，给底部浮岛和底栏留出安全距离。
pub(crate) fn toast_stack_top(viewport_h: f32, settings_open: bool) -> f32 {
    let _ = settings_open;
    (viewport_h - TOAST_BOTTOM_GUTTER - TOAST_BOTTOM_RESERVED - TOAST_H).max(8.0)
}

pub(crate) fn notice_stack_top(viewport_h: f32, settings_open: bool) -> f32 {
    if settings_open {
        let modal_h = crate::ui::settings_modal::settings_height(viewport_h);
        ((viewport_h - modal_h) * 0.5).max(0.0)
            + crate::ui::settings_modal::SETTINGS_HEADER_H
            + 12.0
    } else {
        NOTICE_TOP
    }
}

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

/// 可撤销 Toast 的操作绑定：只撤自己对应的对象与步骤，绝不改取当前栈顶。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastUndoBinding {
    /// 阅读器删除标注：绑定文章与当前文章历史里的那一步。
    Annotation { item_id: String, step_id: u64 },
}

#[derive(Debug, Clone)]
pub struct Toast {
    /// 每次新建 Toast 的唯一编号：异步撤销确认只认自己的编号，不误改后来通知。
    pub id: u64,
    pub text: String,
    pub kind: ToastKind,
    pub tone: Tone,
    pub shown_at: Instant,
    pub expires_at: Option<Instant>,
    /// 撤销请求已发出、等待真实落盘结果：暂时隐藏撤销按钮并暂停过期。
    pub undo_pending: bool,
    /// 绑定到具体操作/对象的撤销目标；`None` 表示沿用既有全局/媒体撤销路径。
    pub undo_binding: Option<ToastUndoBinding>,
    /// 悬停暂停时保留的剩余时间。
    remaining: Duration,
}

impl Toast {
    fn new(
        id: u64,
        text: String,
        kind: ToastKind,
        tone: Tone,
        ttl: Duration,
        now: Instant,
    ) -> Self {
        Self {
            id,
            text,
            kind,
            tone,
            shown_at: now,
            expires_at: Some(now + ttl),
            undo_pending: false,
            undo_binding: None,
            remaining: ttl,
        }
    }

    /// 指针进入 Toast：暂停自动消失，已过时间不再计入。
    pub fn hover(&mut self, now: Instant) {
        // 撤销请求在途时由 `begin_undo_pending` 暂停过期，移入/移出都不能重开倒计时。
        if self.undo_pending {
            return;
        }
        if let Some(at) = self.expires_at.take() {
            self.remaining = at.saturating_duration_since(now);
        }
    }

    /// 指针离开 Toast：从剩余时间继续倒计时。
    pub fn unhover(&mut self, now: Instant) {
        if self.undo_pending {
            return;
        }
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
    /// 保存/导入图片后定位到原资料库中的目标条目（切库后拒绝定位，避免错库跳转）。
    LocateGalleryItem {
        library_root: std::path::PathBuf,
        item_id: crate::ItemId,
    },
    /// 退出被保存失败/超时/未提交草稿取消后，重新走统一退出协调器（不自动保存草稿）。
    RetryExit,
    /// 标签批次提交部分/全部失败后，仅重试失败条目（同库且批次号匹配）。
    RetryTagBatch {
        batch_id: u64,
        library_root: std::path::PathBuf,
    },
    /// 外部本地标签批次失败后，从断点继续保留的剩余队列（仅同库同图可重试）。
    RetryExternalTagBatch {
        batch_id: u64,
        library_root: std::path::PathBuf,
    },
    /// 撤回新建文件夹失败后重试（同库且目标文件夹仍存在才执行）。
    RetryFolderUndo {
        id: crate::api::FolderId,
        name: String,
        library_root: std::path::PathBuf,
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
            NoticeRequest::Undo(text) => {
                let _ = self.push_undo(text, now);
            }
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
        let id = self.id();
        self.toast = Some(Toast::new(
            id,
            text,
            ToastKind::Status,
            Tone::Success,
            TOAST_STATUS_TTL,
            now,
        ));
    }

    /// 撤销型 Toast：保留 8 秒供用户撤销；返回其唯一编号。
    pub fn push_undo(&mut self, text: String, now: Instant) -> u64 {
        let id = self.id();
        self.toast = Some(Toast::new(
            id,
            text,
            ToastKind::Undo,
            Tone::Neutral,
            TOAST_UNDO_TTL,
            now,
        ));
        id
    }

    /// 带操作绑定的撤销 Toast（如阅读器删除标注）：点击只撤绑定的对象与步骤。
    pub fn push_undo_bound(
        &mut self,
        text: String,
        binding: ToastUndoBinding,
        now: Instant,
    ) -> u64 {
        let id = self.push_undo(text, now);
        if let Some(toast) = &mut self.toast {
            toast.undo_binding = Some(binding);
        }
        id
    }

    /// 当前可交互的撤销 Toast 编号（撤销中/已过期均不返回）。
    pub fn current_undo_toast_id(&self, now: Instant) -> Option<u64> {
        self.toast
            .as_ref()
            .filter(|toast| {
                toast.kind == ToastKind::Undo && !toast.is_expired(now) && !toast.undo_pending
            })
            .map(|toast| toast.id)
    }

    /// 指定编号的撤销请求是否仍在等待落盘确认。
    pub fn undo_is_pending(&self, toast_id: u64) -> bool {
        self.toast.as_ref().is_some_and(|toast| {
            toast.id == toast_id && toast.kind == ToastKind::Undo && toast.undo_pending
        })
    }

    /// 标记撤销请求在途：暂停过期并隐藏按钮，但不提前显示成功。
    pub fn begin_undo_pending(&mut self, toast_id: u64, now: Instant) -> bool {
        let Some(toast) = &mut self.toast else {
            return false;
        };
        if toast.id != toast_id
            || toast.kind != ToastKind::Undo
            || toast.undo_pending
            || toast.is_expired(now)
        {
            return false;
        }
        if let Some(at) = toast.expires_at.take() {
            toast.remaining = at.saturating_duration_since(now);
        }
        toast.undo_pending = true;
        true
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
        toast.undo_pending = false;
        toast.text = text.into();
        toast.kind = ToastKind::Resolved;
        toast.tone = Tone::Success;
        toast.shown_at = now;
        toast.expires_at = Some(now + TOAST_RESOLVED_TTL);
        toast.remaining = TOAST_RESOLVED_TTL;
        true
    }

    /// 只确认属于自己的撤销 Toast：编号不符（已被新通知替换）绝不改写新通知。
    pub fn resolve_undo_for(
        &mut self,
        toast_id: u64,
        text: impl Into<String>,
        now: Instant,
    ) -> bool {
        if self.toast.as_ref().is_none_or(|toast| toast.id != toast_id) {
            return false;
        }
        self.resolve_undo(text, now)
    }

    /// 恢复失败：仅当对应 Toast 仍是当前实例时恢复为可点击重试（刷新有效期）。
    pub fn fail_undo(&mut self, toast_id: u64, text: impl Into<String>, now: Instant) -> bool {
        let Some(toast) = &mut self.toast else {
            return false;
        };
        if toast.id != toast_id || toast.kind != ToastKind::Undo {
            return false;
        }
        toast.undo_pending = false;
        toast.text = text.into();
        toast.shown_at = now;
        toast.expires_at = Some(now + TOAST_UNDO_TTL);
        toast.remaining = TOAST_UNDO_TTL;
        true
    }

    /// 键盘撤销成功的状态提示：若当前正展示新的可撤销 Toast 则绝不覆盖它。
    pub fn show_restore_status_if_safe(&mut self, text: String, now: Instant) -> bool {
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| toast.kind == ToastKind::Undo)
        {
            return false;
        }
        self.push_status(text, now);
        true
    }

    /// 通用键盘撤销（非媒体标注）的状态提示：不覆盖正在等待落盘确认的撤销 Toast。
    pub fn show_status_unless_undo_pending(&mut self, text: String, now: Instant) -> bool {
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| toast.kind == ToastKind::Undo && toast.undo_pending)
        {
            return false;
        }
        self.push_status(text, now);
        true
    }

    /// 切库等使旧撤销数据失效时，撤掉旧的撤销按钮 Toast（不影响其他状态提示）。
    pub fn dismiss_undo_toast(&mut self) {
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| toast.kind == ToastKind::Undo)
        {
            self.toast = None;
        }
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

    /// 新扫描开始：显示轻量进度浮卡；先移除旧卡再建新 id，旧卡的关闭回调不会命中新扫描。
    pub(crate) fn show_quiet_scan(&mut self) {
        self.remove_quiet_scan();
        self.push_card(
            QUIET_SCAN_NOTICE_KEY,
            crate::i18n::t("正在扫描图库"),
            "",
            Tone::Neutral,
            None,
            Instant::now(),
        );
    }

    /// 扫描结束 / 取消 / 收起：移除进度浮卡，不影响其他通知。
    pub(crate) fn remove_quiet_scan(&mut self) {
        self.remove_card(QUIET_SCAN_NOTICE_KEY);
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
                toast_active =
                    now.saturating_duration_since(toast.shown_at) < Duration::from_millis(140);
            }
        }
        let cards_entering =
            self.cards.iter().take(NOTICE_MAX).any(|card| {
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

/// 方案 A：桌面端「浏览器插件请求连接」居中确认弹层模型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairPrompt {
    pub request_id: String,
    pub title: String,
    pub body: String,
    /// 键盘焦点当前是否在「允许」；默认 false（停在安全的「拒绝」）。
    pub accept_focused: bool,
}

/// 居中确认弹层文案：交代请求用途与真实目标库名，不展示浏览器/版本演示字段。
pub(crate) fn pair_prompt_copy(library_name: &str) -> (String, String) {
    let title = crate::i18n::t("允许浏览器插件连接？").to_string();
    let body = crate::i18n::tf(
        "Fullfold 捕获将网页和图片保存到「{library}」。",
        &[("library", library_name.to_string())],
    );
    (title, body)
}

/// 由桥推送的请求快照与当前真实库名构造确认弹层模型。
pub(crate) fn pair_prompt_from_info(
    info: &fullfold_bridge::PairRequestInfo,
    library_name: &str,
) -> PairPrompt {
    let (title, body) = pair_prompt_copy(library_name);
    PairPrompt {
        request_id: info.request_id.clone(),
        title,
        body,
        accept_focused: false,
    }
}

/// 迟到的自动配对消息只有在桥里仍确认为同一待确认请求时才允许弹出确认条。
pub(crate) fn pair_request_still_pending(
    pending: Option<&fullfold_bridge::PairRequestInfo>,
    request: &fullfold_bridge::PairRequestInfo,
) -> bool {
    pending.is_some_and(|pending| pending.request_id == request.request_id)
}

/// 批准失败后仅当桥内仍是同一待确认请求时才允许保留/重建可重试确认条；
/// 失效、被清或被其他请求替代时返回 None，不得复活旧确认条。
pub(crate) fn pair_request_retry_pending<'a>(
    request_id: &str,
    pending: Option<&'a fullfold_bridge::PairRequestInfo>,
) -> Option<&'a fullfold_bridge::PairRequestInfo> {
    pending.filter(|pending| pending.request_id == request_id)
}

/// 顶部配对确认条的展示计时：每次展示递增代次，旧计时器不得误清新请求。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PairPromptTimer {
    generation: u64,
}

/// 一次确认条展示的计时凭据：按桥 pending 当前剩余时间计时。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PairPromptDeadline {
    pub(crate) generation: u64,
    pub(crate) request_id: String,
    pub(crate) wait: Duration,
}

impl PairPromptTimer {
    /// 桥重启/换库时作废旧计时器代次，避免旧代次到点误清新确认条。
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// 为当前待确认请求安排计时，返回带代次的凭据。
    pub(crate) fn schedule(
        &mut self,
        pending: &fullfold_bridge::PairRequestInfo,
    ) -> PairPromptDeadline {
        self.generation = self.generation.wrapping_add(1);
        PairPromptDeadline {
            generation: self.generation,
            request_id: pending.request_id.clone(),
            wait: pending.expires_in,
        }
    }

    /// 计时器到点时是否仍对应同一代次、同一请求的当前确认条。
    pub(crate) fn is_current(
        &self,
        deadline: &PairPromptDeadline,
        prompt: Option<&PairPrompt>,
    ) -> bool {
        self.generation == deadline.generation
            && prompt.is_some_and(|prompt| prompt.request_id == deadline.request_id)
    }
}

/// 拒绝按钮按真实结果反馈：过期/被清除时不得提示“已拒绝”。
pub(crate) fn pair_reject_notice(result: &Result<(), String>) -> String {
    match result {
        Ok(()) => crate::i18n::t("已拒绝插件连接请求").to_string(),
        Err(error) => crate::i18n::tf("拒绝插件连接失败：{error}", &[("error", error.clone())]),
    }
}

/// 允许按钮按真实结果反馈：仅成功时才标记已连接并提示允许成功。
pub(crate) fn pair_approve_result(result: &Result<(), String>) -> (bool, String) {
    match result {
        Ok(()) => (
            true,
            crate::i18n::t("已允许插件连接，之后会自动记住本浏览器").to_string(),
        ),
        Err(error) => (
            false,
            crate::i18n::tf("允许插件连接失败：{error}", &[("error", error.clone())]),
        ),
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

mod crash;
mod pdf_export;
mod quiet_scan;
mod render;

#[cfg(test)]
#[path = "../../tests/unit/ui_notifications_tests.rs"]
mod tests;
