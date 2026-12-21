//! 剪贴板图片识别提示的状态机（纯数据 + 计时/记忆逻辑，不直接读写剪贴板）。
//! wasm 演示不启用该桌面能力，保留状态字段但允许相关方法未使用。
#![cfg_attr(target_family = "wasm", allow(dead_code))]
//!
//! 仅在窗口重新获得前台焦点时由应用层写入候选图片；同一张图被忽略/关闭或
//! 成功入库后记住指纹，同一剪贴板图片再次切回不再重复询问。

use crate::*;

/// 浮条自动收起时长（悬停期间暂停）。
pub(crate) const CLIPBOARD_PROMPT_TTL: Duration = Duration::from_secs(12);
/// 入场淡入时长（秒）。
pub(crate) const CLIPBOARD_PROMPT_ENTER_S: f32 = 0.14;
/// 到期前离场淡出时长（秒）。
pub(crate) const CLIPBOARD_PROMPT_LEAVE_S: f32 = 0.20;
/// 悬停暂停恢复时的最小剩余时长，避免 0ms 瞬间消失。
const MIN_RESUME: Duration = Duration::from_millis(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClipboardPromptPhase {
    /// 等待决定：缩略图/尺寸已就绪，可加入或忽略。
    Ready,
    /// 正在后台导入到图库收件箱。
    Importing,
    /// 导入失败：保留原因与重试入口，不自动消失。
    Failed(String),
}

pub(crate) struct ClipboardPrompt {
    /// GPUI 剪贴板图片的哈希 id（同一进程内源图快速去重）。
    pub(crate) source_id: u64,
    /// 原始剪贴板图片字节（确认加入时原样交给导入管线）。
    pub(crate) bytes: Vec<u8>,
    /// 原图 SHA-256 指纹（忽略/导入后记忆）。
    pub(crate) fingerprint: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) byte_len: u64,
    /// 实际图片格式扩展名（用于生成带正确扩展名的文件名）。
    pub(crate) ext: &'static str,
    /// 静态缩略图（PNG，内存持有，不落盘）。
    pub(crate) preview: Arc<Image>,
    pub(crate) phase: ClipboardPromptPhase,
    pub(crate) queued: bool,
    pub(crate) shown_at: Instant,
    pub(crate) expires_at: Option<Instant>,
    pub(crate) remaining: Duration,
}

impl ClipboardPrompt {
    pub(crate) fn new(
        source_id: u64,
        bytes: Vec<u8>,
        fingerprint: String,
        width: u32,
        height: u32,
        byte_len: u64,
        ext: &'static str,
        preview: Arc<Image>,
        now: Instant,
    ) -> Self {
        Self {
            source_id,
            bytes,
            fingerprint,
            width,
            height,
            byte_len,
            ext,
            preview,
            phase: ClipboardPromptPhase::Ready,
            queued: false,
            shown_at: now,
            expires_at: Some(now + CLIPBOARD_PROMPT_TTL),
            remaining: CLIPBOARD_PROMPT_TTL,
        }
    }

    /// 入场淡入 + 到期前淡出透明度。
    pub(crate) fn alpha(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.shown_at).as_secs_f32();
        let enter = (elapsed / CLIPBOARD_PROMPT_ENTER_S).clamp(0.0, 1.0);
        let leave = self
            .expires_at
            .map(|at| {
                (at.saturating_duration_since(now).as_secs_f32() / CLIPBOARD_PROMPT_LEAVE_S)
                    .clamp(0.0, 1.0)
            })
            .unwrap_or(1.0);
        enter.min(leave)
    }

    pub(crate) fn pause_timer(&mut self, now: Instant) {
        if self.phase != ClipboardPromptPhase::Ready {
            return;
        }
        if let Some(at) = self.expires_at.take() {
            self.remaining = at.saturating_duration_since(now);
        }
    }

    pub(crate) fn resume_timer(&mut self, now: Instant) {
        if self.queued || self.phase != ClipboardPromptPhase::Ready || self.expires_at.is_some() {
            return;
        }
        self.expires_at = Some(now + self.remaining.max(MIN_RESUME));
    }
}

/// 正在后台解析的剪贴板图片候选：`generation` 隔离迟到的旧任务。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PreparingClipboardPrompt {
    pub(crate) generation: u64,
    pub(crate) source_id: u64,
}

#[derive(Default)]
pub(crate) struct ClipboardPromptState {
    pub(crate) prompt: Option<ClipboardPrompt>,
    pub(crate) preparing: Option<PreparingClipboardPrompt>,
    /// Windows 后台读取剪贴板候选的 generation（此时尚未拿到 source_id）。
    pub(crate) reading: Option<u64>,
    /// 最近一次被忽略/关闭/成功入库/判定重复的原图指纹与会话内快速源 id。
    pub(crate) remembered_fingerprint: Option<String>,
    pub(crate) remembered_source_id: Option<u64>,
    /// 无法解码的源图 id：同一剪贴板图片不再反复后台解析。
    pub(crate) skipped_source_id: Option<u64>,
    /// 异步解析/导入回包代次。
    pub(crate) generation: u64,
    /// 是否有由剪贴板提示发起的导入任务在途（ImportDone 据此路由）。
    pub(crate) import_in_flight: bool,
    /// 主窗口当前是否处于前台聚焦态。
    pub(crate) active: bool,
}

impl ClipboardPromptState {
    /// 换库：作废在途解析与提示（旧库导入回包也不再认领）。
    pub(crate) fn reset_for_library(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.prompt = None;
        self.preparing = None;
        self.reading = None;
        self.remembered_fingerprint = None;
        self.remembered_source_id = None;
        self.skipped_source_id = None;
        self.import_in_flight = false;
    }

    /// 开始后台读取剪贴板候选：推进代次并作废更早的准备/读取任务。
    pub(crate) fn begin_candidate_read(&mut self) -> u64 {
        self.preparing = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.reading = Some(generation);
        generation
    }

    /// 后台读取回包是否仍有效：必须对应当前读取、代次未推进且窗口仍在前台。
    pub(crate) fn is_candidate_read_current(&self, generation: u64) -> bool {
        self.reading == Some(generation) && self.generation == generation && self.active
    }

    /// 在 UI 线程消费后台读取回包：过期或已失活/切换时返回 `false`，不得落地结果。
    pub(crate) fn finish_candidate_read(&mut self, generation: u64) -> bool {
        if !self.is_candidate_read_current(generation) {
            return false;
        }
        self.reading = None;
        true
    }

    /// 取消仍在后台读取/解析的候选（代次递增，迟到结果丢弃）。
    pub(crate) fn cancel_preparing(&mut self) {
        let pending = self.preparing.take().is_some() | self.reading.take().is_some();
        if pending {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// 记住当前图片指纹：同一张图再次切回前台不再重复询问。
    pub(crate) fn remember(&mut self, fingerprint: String, source_id: u64) {
        self.remembered_fingerprint = Some(fingerprint);
        self.remembered_source_id = Some(source_id);
        self.skipped_source_id = None;
    }

    /// 剪贴板内容已变成非图片或另一张图：清空记忆，避免旧指纹误挡新图。
    pub(crate) fn clear_memory(&mut self) {
        self.remembered_fingerprint = None;
        self.remembered_source_id = None;
    }

    /// 准备结果落地前的指纹去重：同一张图即使剪贴板来源 id 变化（例如 Windows
    /// 剪贴板序列号在重复复制后递增）也继续抑制；内容不同才清空旧记忆并放行。
    pub(crate) fn should_present_prepared(&mut self, source_id: u64, fingerprint: &str) -> bool {
        if self.remembered_fingerprint.as_deref() == Some(fingerprint) {
            self.remembered_source_id = Some(source_id);
            return false;
        }
        self.clear_memory();
        true
    }

    /// 同一源图是否已在提示/解析中、或刚被忽略/成功处理/判定不可用。
    pub(crate) fn is_source_suppressed(&self, source_id: u64) -> bool {
        if self.remembered_source_id == Some(source_id) || self.skipped_source_id == Some(source_id)
        {
            return true;
        }
        if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.source_id == source_id)
        {
            return true;
        }
        self.preparing
            .as_ref()
            .is_some_and(|preparing| preparing.source_id == source_id)
    }

    /// 悬停浮条：暂停/恢复自动收起计时。
    pub(crate) fn hover(&mut self, hovered: bool, now: Instant) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        if hovered {
            prompt.pause_timer(now);
        } else {
            prompt.resume_timer(now);
        }
    }

    /// 窗口失活：取消后台解析并暂停已显示提示的自动收起计时。
    pub(crate) fn on_window_inactive(&mut self, now: Instant) {
        self.active = false;
        self.cancel_preparing();
        if let Some(prompt) = &mut self.prompt {
            prompt.pause_timer(now);
        }
    }

    /// 窗口重新激活：恢复计时（随后由应用层核对剪贴板是否有新图）。
    pub(crate) fn on_window_active(&mut self, now: Instant) {
        self.active = true;
        if let Some(prompt) = &mut self.prompt {
            prompt.resume_timer(now);
        }
    }

    /// 动画帧时钟：到期时把当前提示指纹记为已忽略并收起；返回是否仍需继续驱动帧。
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        if !self.active {
            return false;
        }
        let Some(prompt) = self.prompt.as_ref() else {
            return false;
        };
        if prompt.phase == ClipboardPromptPhase::Ready
            && prompt.expires_at.is_some_and(|at| now >= at)
        {
            let prompt = self.prompt.take().expect("prompt checked above");
            self.remember(prompt.fingerprint, prompt.source_id);
            return false;
        }
        match prompt.phase {
            ClipboardPromptPhase::Ready if prompt.expires_at.is_some() => true,
            _ => {
                now.saturating_duration_since(prompt.shown_at).as_secs_f32()
                    < CLIPBOARD_PROMPT_ENTER_S
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/clipboard_prompt_state_tests.rs"]
mod tests;
