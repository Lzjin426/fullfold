//! 启动闪退通知卡状态（非阻断、不抢焦点；忽略/发送成功即清除）。

use crate::crash_report::CrashRecord;

/// 通知卡去重 key（复用 NoticeCenter 持久通知卡）。
pub(crate) const CRASH_NOTICE_KEY: &str = "crash-report";

#[derive(Clone, Debug, Default)]
pub(crate) struct CrashNoticeState {
    /// 当前待展示/待上报的最近一次崩溃摘要。
    pub pending: Option<CrashRecord>,
    /// 是否已把通知卡压入 NoticeCenter（只推一次，连续崩溃不堆叠）。
    pub notice_pushed: bool,
    /// 是否展开「将发送的内容」预览。
    pub preview_open: bool,
    /// 是否正在提交。
    pub sending: bool,
    /// 最近一次提交失败的温和原因。
    pub error: Option<String>,
    /// 发送代次：忽略/重新发送后迟到回包不误改当前状态。
    pub generation: u64,
}

impl CrashNoticeState {
    pub(crate) fn new(pending: Option<CrashRecord>) -> Self {
        Self {
            pending,
            ..Self::default()
        }
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn mark_notice_pushed(&mut self) {
        self.notice_pushed = true;
    }

    pub(crate) fn toggle_preview(&mut self) {
        if self.pending.is_some() && !self.sending {
            self.preview_open = !self.preview_open;
        }
    }

    /// 忽略或关闭卡片：立刻清除待报标记并作废在途回包，不再反复弹。
    pub(crate) fn ignore(&mut self) {
        self.pending = None;
        self.preview_open = false;
        self.sending = false;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
    }

    /// 点击「发送崩溃信息」：返回本次代次与锁定摘要；发送中/无待报时返回 None。
    pub(crate) fn begin_send(&mut self) -> Option<(u64, CrashRecord)> {
        if self.sending {
            return None;
        }
        let record = self.pending.clone()?;
        self.sending = true;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        Some((self.generation, record))
    }

    /// 失败/离线/无端点：保留待报与卡片，允许重试或关闭。返回是否匹配当前代次。
    pub(crate) fn fail_send(&mut self, generation: u64, message: String) -> bool {
        if generation != self.generation || self.pending.is_none() {
            return false;
        }
        self.sending = false;
        self.error = Some(message);
        true
    }

    /// 发送成功：清除本地待报并收起卡片。返回是否匹配当前代次。
    pub(crate) fn succeed_send(&mut self, generation: u64) -> bool {
        if generation != self.generation || self.pending.is_none() {
            return false;
        }
        self.pending = None;
        self.preview_open = false;
        self.sending = false;
        self.error = None;
        true
    }

    /// 将发送内容预览文本（已脱敏摘要描述）。
    pub(crate) fn preview_text(&self) -> String {
        self.pending
            .as_ref()
            .map(crate::crash_report::crash_description)
            .unwrap_or_default()
    }

    /// 通知卡标题：与普通反馈区分。
    pub(crate) fn card_title(&self) -> &'static str {
        crate::i18n::t("上次 Fullfold 似乎异常退出了")
    }

    /// 通知卡正文（简短说明，不阻断使用）。
    pub(crate) fn card_body(&self) -> &'static str {
        crate::i18n::t(
            "愿意把本次崩溃摘要（仅含版本、系统与出错位置，不含任何图库内容）发给我们排查吗？",
        )
    }
}

#[cfg(test)]
#[path = "../../tests/unit/crash_state_tests.rs"]
mod tests;
