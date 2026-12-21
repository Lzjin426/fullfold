//! 设置 → 意见反馈的界面状态（草稿、附件、提交回执与「我的反馈」缓存）。

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::input::TextareaState;
use gpui_kit::{Entity, Image};

use crate::feedback::{
    FeedbackDetail, FeedbackError, FeedbackKind, FeedbackRecord, ImageKind, MAX_SCREENSHOTS,
    ValidationError, validate_description,
};

/// 已选图片（仅存于内存草稿，不保存本地路径）。
pub(crate) struct FeedbackAttachment {
    pub bytes: Vec<u8>,
    pub kind: ImageKind,
    pub preview: Option<Arc<Image>>,
}

impl FeedbackAttachment {
    pub(crate) fn size_label(&self) -> String {
        let bytes = self.bytes.len();
        if bytes >= 1024 * 1024 {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        } else if bytes >= 1024 {
            format!("{:.0} KB", bytes as f64 / 1024.0)
        } else {
            format!("{bytes} B")
        }
    }
}

/// 提交动作状态机：Idle/Failed 可提交，Submitting/Success 均防止重复提交。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FeedbackSubmitState {
    Idle,
    Submitting,
    Success { number: u64, tracking_id: String },
    Failed { error: FeedbackError },
}

impl FeedbackSubmitState {
    pub(crate) fn allows_submit(&self) -> bool {
        matches!(self, Self::Idle | Self::Failed { .. })
    }

    pub(crate) fn is_submitting(&self) -> bool {
        matches!(self, Self::Submitting)
    }

    pub(crate) fn success(&self) -> Option<(u64, &str)> {
        match self {
            Self::Success {
                number,
                tracking_id,
            } => Some((*number, tracking_id.as_str())),
            _ => None,
        }
    }
}

/// 单条反馈的远端状态缓存。
pub(crate) enum FeedbackDetailState {
    Loading,
    Loaded {
        detail: FeedbackDetail,
        previews: Vec<Option<Arc<Image>>>,
    },
    Failed { error: FeedbackError },
}

pub(crate) struct FeedbackState {
    pub kind: FeedbackKind,
    pub description: String,
    pub description_input: Option<Entity<TextareaState>>,
    pub description_error: Option<&'static str>,
    pub attachments: Vec<FeedbackAttachment>,
    pub attachment_error: Option<&'static str>,
    pub attachment_busy: bool,
    /// 正在等待系统文件选择器返回（防重复打开与提交竞态）。
    pub attachment_picking: bool,
    /// 附件读取代次：读取中禁止提交/重复拖入；提交成功清空草稿后迟到结果作废。
    pub attachment_gen: u64,
    pub submit: FeedbackSubmitState,
    /// 本机保存的反馈记录（编号 + 追踪 token，最新在前）。
    pub records: Vec<FeedbackRecord>,
    pub records_loaded: bool,
    pub details: HashMap<u64, FeedbackDetailState>,
    /// 状态查询代次：切换/重新刷新后丢弃旧线程的迟到结果。
    pub refresh_gen: u64,
    pub refresh_pending: bool,
}

impl Default for FeedbackState {
    fn default() -> Self {
        Self {
            kind: FeedbackKind::Bug,
            description: String::new(),
            description_input: None,
            description_error: None,
            attachments: Vec::new(),
            attachment_error: None,
            attachment_busy: false,
            attachment_picking: false,
            attachment_gen: 0,
            submit: FeedbackSubmitState::Idle,
            records: Vec::new(),
            records_loaded: false,
            details: HashMap::new(),
            refresh_gen: 0,
            refresh_pending: false,
        }
    }
}

impl FeedbackState {
    /// 尝试进入提交中；已在提交中、已成功或附件仍在读取时返回 `false`（防重复提交与竞态）。
    /// 附件读取、选图弹窗或提交中均视为附件侧忙碌（界面禁用拖拽/点击/提交）。
    pub(crate) fn attachment_working(&self) -> bool {
        self.attachment_busy || self.attachment_picking
    }

    pub(crate) fn begin_submit(&mut self) -> bool {
        if self.attachment_working() || !self.submit.allows_submit() {
            return false;
        }
        self.submit = FeedbackSubmitState::Submitting;
        true
    }

    /// 打开系统图片选择器前占位：已有读取/弹窗或提交中拒绝重复打开。
    pub(crate) fn begin_attachment_pick(&mut self) -> bool {
        if self.attachment_working() || self.submit.is_submitting() {
            return false;
        }
        self.attachment_picking = true;
        self.attachment_error = None;
        true
    }

    /// 系统选择器返回（选中或取消）后释放占位。
    pub(crate) fn finish_attachment_pick(&mut self) {
        self.attachment_picking = false;
    }

    /// 开始读取本次拖入/选择的图片：先按「已有 + 本次」整批校验上限，超限立即报错且不进入读取；
    /// 读取中 / 选择器打开 / 提交中拒绝重复进入。成功返回本次读取代次。
    pub(crate) fn begin_attachment_read(&mut self, incoming: usize) -> Option<u64> {
        if self.attachments.len().saturating_add(incoming) > MAX_SCREENSHOTS {
            self.attachment_error = Some(ValidationError::TooManyScreenshots.message_key());
            return None;
        }
        if self.attachment_working() || self.submit.is_submitting() {
            return None;
        }
        self.attachment_gen = self.attachment_gen.wrapping_add(1);
        self.attachment_busy = true;
        self.attachment_error = None;
        Some(self.attachment_gen)
    }

    /// 后台读取完成时检查代次：提交成功清空草稿后的迟到结果不得写回新草稿。
    pub(crate) fn attachment_read_current(&self, generation: u64) -> bool {
        self.attachment_gen == generation
    }

    /// 结束当前附件读取状态（成功或失败都需收尾）。
    pub(crate) fn finish_attachment_read(&mut self) {
        self.attachment_busy = false;
    }

    /// 提交成功：记录回执、清空草稿附件与描述，并保留「我的反馈」列表。
    pub(crate) fn apply_submit_success(
        &mut self,
        number: u64,
        tracking_id: String,
        records: Vec<FeedbackRecord>,
    ) {
        self.submit = FeedbackSubmitState::Success {
            number,
            tracking_id,
        };
        self.description.clear();
        self.description_error = None;
        self.attachments.clear();
        self.attachment_error = None;
        self.attachment_busy = false;
        self.attachment_picking = false;
        // 推进读取代次，清空草稿后任何在途读取结果都不再落入新草稿。
        self.attachment_gen = self.attachment_gen.wrapping_add(1);
        self.records = records;
        self.records_loaded = true;
        self.details
            .insert(number, FeedbackDetailState::Loading);
    }

    /// 提交失败：保留全部草稿与附件，仅记录错误以便重试。
    pub(crate) fn apply_submit_failure(&mut self, error: FeedbackError) {
        self.submit = FeedbackSubmitState::Failed { error };
    }

    /// 成功回执上的「继续反馈」：回到空白表单。
    pub(crate) fn reset_after_success(&mut self) {
        if matches!(self.submit, FeedbackSubmitState::Success { .. }) {
            self.submit = FeedbackSubmitState::Idle;
            self.description_error = None;
            self.attachment_error = None;
        }
    }

    /// 把一次选择的图片加入草稿前检查总数上限（0～3 张，超限拦截）。
    pub(crate) fn add_attachments(
        &mut self,
        incoming: Vec<FeedbackAttachment>,
    ) -> Result<(), &'static str> {
        if self.attachments.len() + incoming.len() > MAX_SCREENSHOTS {
            self.attachment_error = Some(ValidationError::TooManyScreenshots.message_key());
            return Err(ValidationError::TooManyScreenshots.message_key());
        }
        self.attachments.extend(incoming);
        self.attachment_error = None;
        Ok(())
    }

    /// 提交前本地校验问题描述并写入行内错误；返回是否可提交。
    pub(crate) fn validate_description_field(&mut self) -> bool {
        match validate_description(&self.description) {
            Ok(()) => {
                self.description_error = None;
                true
            }
            Err(error) => {
                self.description_error = Some(error.message_key());
                false
            }
        }
    }
}

/// 反馈错误文案（统一走 i18n；供界面与测试共用）。
pub(crate) fn error_message(error: &FeedbackError) -> String {
    crate::i18n::t(error.message_key()).to_string()
}

/// 校验问题描述并返回行内错误键（无错误返回 `None`）。
pub(crate) fn description_error_key(description: &str) -> Option<&'static str> {
    validate_description(description).err().map(|error| error.message_key())
}

