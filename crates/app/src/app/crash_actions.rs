//! 启动闪退通知卡动作：主界面就绪后温和询问、用户点击才发送、忽略即清除。

use crate::crash_report;
use crate::feedback::{CreatedFeedback, FeedbackError};
use crate::state::crash::CRASH_NOTICE_KEY;
use crate::ui::notifications::Tone;
use crate::*;

impl AppView {
    /// 主界面就绪后（挂载图库或显示欢迎页）推一条非阻断温和通知卡；只推一次。
    pub(crate) fn maybe_show_crash_notice(&mut self, cx: &mut Context<Self>) {
        if self.crash.notice_pushed || !self.crash.has_pending() {
            return;
        }
        self.crash.mark_notice_pushed();
        let title = self.crash.card_title().to_string();
        let body = self.crash.card_body().to_string();
        self.notices.push_card(
            CRASH_NOTICE_KEY,
            title,
            body,
            Tone::Neutral,
            None,
            Instant::now(),
        );
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub(crate) fn crash_notice_toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.crash.toggle_preview();
        cx.notify();
    }

    /// 忽略或关闭卡片：立刻清除待报标记并收起卡片，之后不再反复弹。
    pub(crate) fn crash_notice_ignore(&mut self, cx: &mut Context<Self>) {
        self.crash.ignore();
        self.notices.remove_card(CRASH_NOTICE_KEY);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 用户点击「发送崩溃信息」后才提交；不写入本地「我的反馈」追踪列表。
    #[cfg(target_family = "wasm")]
    pub(crate) fn crash_notice_send(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((generation, _record)) = self.crash.begin_send() else {
            cx.notify();
            return;
        };
        let message = crate::i18n::t(FeedbackError::NotConfigured.message_key()).to_string();
        let _ = self.crash.fail_send(generation, message);
        cx.notify();
    }

    /// 桌面端：在后台线程提交，结果回到 UI；发送中保持卡片可见。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn crash_notice_send(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((generation, record)) = self.crash.begin_send() else {
            cx.notify();
            return;
        };
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let result = match crate::feedback::default_feedback_api() {
                Ok(api) => crash_report::submit_crash_via(api.as_ref(), &record),
                Err(error) => Err(error),
            };
            let _ = tx.send_blocking(result);
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let _ = this.update_in(cx, |this, _window, cx| {
                this.apply_crash_send_result(generation, result, cx);
            });
        })
        .detach();
    }

    /// 落地发送结果：成功清待报并轻提示；失败/离线保留卡片允许重试或关闭，不卡界面。
    pub(crate) fn apply_crash_send_result(
        &mut self,
        generation: u64,
        result: std::result::Result<CreatedFeedback, FeedbackError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(_created) => {
                if self.crash.succeed_send(generation) {
                    self.notices.remove_card(CRASH_NOTICE_KEY);
                    self.show_notice(crate::i18n::t("已收到，感谢帮助改进").into());
                    #[cfg(feature = "devtools")]
                    {
                        self.dev_dirty = true;
                    }
                }
            }
            Err(error) => {
                let message = crate::i18n::t(error.message_key()).to_string();
                let _ = self.crash.fail_send(generation, message);
            }
        }
        cx.notify();
    }

    /// 供单测驱动：用显式摘要初始化（不触碰真实日志目录）。
    #[cfg(test)]
    pub(crate) fn set_crash_pending_for_test(&mut self, record: Option<crate::crash_report::CrashRecord>) {
        self.crash = crate::state::crash::CrashNoticeState::new(record);
    }
}
