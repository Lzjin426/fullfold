//! Windows 可取消会话结束（WM_QUERYENDSESSION）保护：有未保存/进行中的任务时阻止关机或注销。

use crate::app::exit_guard::{EXIT_NOTICE_KEY, ExitBlockers, ExitIntent};
use crate::ui::notifications::NoticeAction;
use crate::*;

#[cfg(target_os = "windows")]
impl AppView {
    /// 返回 true 放行系统结束会话；false 阻止本次关机/注销并留下重试入口。
    pub(crate) fn prepare_windows_session_end(&mut self, cx: &mut Context<Self>) -> bool {
        if self.update_restart.is_launching() {
            return true;
        }
        self.sync_media_note_editor_text(cx);
        self.sync_active_annotation_draft(cx);
        // 页内浮层正在编辑时先请求冲刷；系统结束会话不等待异步回包，仍会因屏障而阻止退出。
        let _ = self.ensure_video_overlay_flush_started(cx);
        let blockers = ExitBlockers::from_states(&self.video, &self.media_notes)
            .with_annotation_drafts(self.annotation_drafts.has_drafts());
        if !blockers.has_any() {
            #[cfg(not(target_family = "wasm"))]
            crate::crash_report::end_session(&crate::logging::log_dir());
            return true;
        }
        let intent = if self.update_restart.is_active() {
            ExitIntent::RestartForUpdate
        } else {
            self.exit
                .pending()
                .map(|pending| pending.intent)
                .unwrap_or(ExitIntent::QuitApp)
        };
        // 取消未启动的退出/更新等待与更新请求；用户处理后可通过重试卡再次发起，零副作用。
        self.exit.block_with_retry(intent);
        self.update_restart.cancel_pending();
        self.notify_important(
            EXIT_NOTICE_KEY,
            crate::i18n::t("系统正在结束会话，已阻止退出"),
            crate::i18n::t("有未保存的草稿或正在保存、下载的任务，请处理后再重试退出。").to_string(),
            true,
            Some(NoticeAction::RetryExit),
        );
        cx.notify();
        false
    }
}
