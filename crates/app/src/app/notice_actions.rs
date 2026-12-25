//! 通知卡动作按钮的统一执行入口（真实点击与 devtools 指令共用，避免双份行为）。

use crate::*;

impl AppView {
    pub(crate) fn perform_notice_action(
        &mut self,
        action: Option<ui::notifications::NoticeAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ui::notifications::NoticeAction;
        match action {
            Some(NoticeAction::RetryRescan) => {
                self.bg.send(Job::Rescan);
                self.show_notice(crate::i18n::t("正在重新扫描储存库…").into());
            }
            Some(NoticeAction::OpenConnections) => {
                self.open_settings(ui::settings_modal::SettingsTab::Connections, cx);
            }
            Some(NoticeAction::OpenExtension) => {
                self.open_settings(ui::settings_modal::SettingsTab::Extension, cx);
            }
            Some(NoticeAction::OpenVideoSettings) => {
                self.open_settings(ui::settings_modal::SettingsTab::Advanced, cx);
            }
            Some(NoticeAction::OpenLogFolder) => self.open_log_folder(cx),
            Some(NoticeAction::RetryTagCleanup {
                library_root,
                name,
                delete_id,
            }) => {
                self.retry_tag_cleanup_action(library_root, name, delete_id);
            }
            Some(NoticeAction::LocateGalleryItem {
                library_root,
                item_id,
            }) => self.locate_saved_gallery_item(library_root, item_id, cx),
            Some(NoticeAction::RetryExit) => self.retry_exit_from_notice(window, cx),
            Some(NoticeAction::RetryTagBatch {
                batch_id,
                library_root,
            }) => self.retry_failed_tag_batch(batch_id, library_root, cx),
            Some(NoticeAction::RetryExternalTagBatch {
                batch_id,
                library_root,
            }) => self.retry_failed_external_tag_batch(batch_id, library_root, cx),
            Some(NoticeAction::RetryFolderUndo {
                id,
                name,
                library_root,
            }) => self.retry_folder_undo(id, name, library_root, cx),
            Some(NoticeAction::CancelImport) | None => {}
        }
    }
}
