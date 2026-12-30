//! A4 PDF 导出状态：后台在途锁、右下角轻提示与失败重试请求。

use std::path::PathBuf;
use std::time::Duration;

use crate::api::ItemId;
use web_time::Instant;

/// 右下角 PDF 导出轻提示自动消失时长（成功态）。
pub(crate) const PDF_TOAST_SUCCESS_TTL: Duration = Duration::from_secs(8);

/// 统一 PDF 导出入口的平台预检：当前平台不支持时清掉弹窗的导出中状态并写入错误提示，
/// 避免提交前已置位 `exporting=true` 的弹窗卡死；支持时保持现有状态不变。
pub(crate) fn gate_pdf_export_platform(
    supported: bool,
    exporting: &mut bool,
    error: &mut Option<String>,
) -> Result<(), String> {
    if supported {
        return Ok(());
    }
    *exporting = false;
    let message = crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string();
    *error = Some(message.clone());
    Err(message)
}

/// 一次可重试的 PDF 导出请求（保留批注开关与当前阅读字体）。
#[derive(Debug, Clone)]
pub(crate) struct PdfExportRequest {
    pub ids: Vec<ItemId>,
    pub include_highlights: bool,
    pub title_override: Option<String>,
    pub font_family: Option<String>,
    pub font_preset: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PdfToastTone {
    Success,
    Failure,
}

/// 右下角轻提示：成功显示「打开文件 / 在访达（资源管理器）中显示」，失败显示「重试」。
#[derive(Debug, Clone)]
pub(crate) struct PdfExportToast {
    pub id: u64,
    pub tone: PdfToastTone,
    pub text: String,
    pub path: Option<PathBuf>,
    pub shown_at: Instant,
    pub expires_at: Option<Instant>,
    pub remaining: Duration,
    pub hovered: bool,
}

impl PdfExportToast {
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        if let Some(at) = self.expires_at
            && now >= at
        {
            return false;
        }
        true
    }

    pub(crate) fn alpha(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.shown_at).as_secs_f32();
        let enter = (elapsed / 0.16).clamp(0.0, 1.0);
        let leave = self
            .expires_at
            .map(|at| {
                let left = at.saturating_duration_since(now).as_secs_f32();
                (left / 0.22).clamp(0.0, 1.0)
            })
            .unwrap_or(1.0);
        enter.min(leave)
    }

    pub(crate) fn hover(&mut self, hovered: bool, now: Instant) {
        self.hovered = hovered;
        if hovered {
            if let Some(at) = self.expires_at.take() {
                self.remaining = at.saturating_duration_since(now);
            }
        } else if self.expires_at.is_none() && self.tone == PdfToastTone::Success {
            self.expires_at = Some(now + self.remaining);
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct PdfExportState {
    pub in_flight: bool,
    pub toast: Option<PdfExportToast>,
    pub last_request: Option<PdfExportRequest>,
    pub attempts: u64,
    next_id: u64,
}

impl PdfExportState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// 开始一次导出：记录请求用于失败重试，并清掉旧提示。
    pub(crate) fn begin(&mut self, request: PdfExportRequest) {
        self.in_flight = true;
        self.last_request = Some(request);
        self.toast = None;
        self.attempts = self.attempts.saturating_add(1);
    }

    pub(crate) fn finish_success(&mut self, path: PathBuf, count: usize, now: Instant) {
        self.in_flight = false;
        let text = if count > 1 {
            crate::i18n::tf("已导出 {n} 篇 A4 PDF", &[("n", count.to_string())])
        } else {
            crate::i18n::t("已导出 A4 PDF").to_string()
        };
        let id = self.next_id();
        self.toast = Some(PdfExportToast {
            id,
            tone: PdfToastTone::Success,
            text,
            path: Some(path),
            shown_at: now,
            expires_at: Some(now + PDF_TOAST_SUCCESS_TTL),
            remaining: PDF_TOAST_SUCCESS_TTL,
            hovered: false,
        });
    }

    pub(crate) fn finish_failure(&mut self, message: String, now: Instant) {
        self.in_flight = false;
        let id = self.next_id();
        self.toast = Some(PdfExportToast {
            id,
            tone: PdfToastTone::Failure,
            text: message,
            path: None,
            shown_at: now,
            // 失败提示保留到用户重试或关闭，不自动消失。
            expires_at: None,
            remaining: Duration::ZERO,
            hovered: false,
        });
    }

    pub(crate) fn dismiss(&mut self) {
        self.toast = None;
    }

    /// 到期收起需要帧推进；返回是否仍应保持动画帧循环。
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let Some(toast) = &mut self.toast else {
            return false;
        };
        if !toast.tick(now) {
            self.toast = None;
            return false;
        }
        toast.alpha(now) < 1.0 || toast.expires_at.is_some()
    }
}
