//! 标签删除后的外部关联清理 UI：部分失败卡、重试按钮有效期与迟到回包隔离。

use super::*;
use crate::state::tag_cleanup::tag_cleanup_card_key;
use fullfold_core::normalize_tag_name;
use crate::ui::notifications::NoticeAction;

impl AppView {
    /// 全局删标部分成功 / 外部关联重试清理回包：仅当前库、当前仍有效的同一次删除才处理。
    pub(crate) fn handle_tag_cleanup_message(
        &mut self,
        msg: crate::bg::Msg,
        cx: &mut Context<Self>,
    ) {
        let current_root = self.lib.as_ref().map(|lib| lib.root.clone());
        match msg {
            crate::bg::Msg::TagDeletePartial {
                library_root,
                name,
                delete_id,
                error,
            } => {
                if current_root.as_deref() != Some(library_root.as_path()) {
                    return;
                }
                let Some(normalized) = normalize_tag_name(&name) else {
                    return;
                };
                if let Some(old_id) =
                    self.tag_cleanup
                        .register_partial(&library_root, &normalized, delete_id)
                {
                    self.notices.remove_card(&tag_cleanup_card_key(old_id));
                }
                self.refresh_stats();
                self.load_selection();
                self.request_query(false);
                self.pending_deleted_tag = None;
                self.cancel_quiet_folder_filter_restoring();
                self.quiet.external_tags.clear();
                self.notify_tag_delete_partial(&library_root, &normalized, delete_id, &error);
                cloud_note_local_change!(self, cx);
            }
            crate::bg::Msg::ExternalFolderTagCleanupDone {
                library_root,
                name,
                delete_id,
                result,
            } => {
                // 旧任务/旧库/已被重建或再次删除替代的迟到回包：整条忽略，不碰新通知与提示。
                if !self.tag_cleanup.reply_is_current(
                    current_root.as_deref(),
                    &library_root,
                    &name,
                    delete_id,
                ) {
                    return;
                }
                match result {
                    Ok(crate::bg::TagCleanupOutcome::Cleaned) => {
                        if !self
                            .tag_cleanup
                            .complete_if_current(&library_root, &name, delete_id)
                        {
                            return;
                        }
                        self.refresh_stats();
                        self.load_selection();
                        self.request_query(false);
                        self.cancel_quiet_folder_filter_restoring();
                        self.quiet.external_tags.clear();
                        self.notices.remove_card(&tag_cleanup_card_key(delete_id));
                        let normalized =
                            normalize_tag_name(&name).unwrap_or_else(|| name.clone());
                        self.show_notice(crate::i18n::tf("已清理标签 #{name} 的外部关联", &[("name", normalized)]));
                    }
                    Ok(crate::bg::TagCleanupOutcome::Stale) => {
                        if !self
                            .tag_cleanup
                            .complete_if_current(&library_root, &name, delete_id)
                        {
                            return;
                        }
                        self.notices.remove_card(&tag_cleanup_card_key(delete_id));
                        let normalized =
                            normalize_tag_name(&name).unwrap_or_else(|| name.clone());
                        self.show_notice(crate::i18n::tf("标签 #{name} 已重新存在或删除已失效，旧的清理已取消", &[("name", normalized)]));
                    }
                    Err(error) => {
                        let Some(normalized) = normalize_tag_name(&name) else {
                            return;
                        };
                        self.notify_tag_delete_partial(
                            &library_root,
                            &normalized,
                            delete_id,
                            &error,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn notify_tag_delete_partial(
        &mut self,
        library_root: &std::path::Path,
        name: &str,
        delete_id: u64,
        error: &str,
    ) {
        // 同一库同一标签只保留最新一张失败卡，旧周期卡片先撤掉。
        let stale_keys: Vec<String> = self
            .notices
            .cards
            .iter()
            .filter_map(|card| match &card.action {
                Some(NoticeAction::RetryTagCleanup {
                    library_root: card_root,
                    name: card_name,
                    delete_id: card_id,
                }) if *card_id != delete_id
                    && card_root == library_root
                    && normalize_tag_name(card_name).as_deref() == Some(name) =>
                {
                    Some(card.key.clone())
                }
                _ => None,
            })
            .collect();
        for key in stale_keys {
            self.notices.remove_card(&key);
        }
        self.notify_important(
            tag_cleanup_card_key(delete_id),
            crate::i18n::t("标签已从主库移除，但外部关联清理失败"),
            format!(
                "{}（{}）",
                error,
                crate::i18n::t("损坏或不可访问的外部标签文件会保持原样；修复后可点「重试清理」只重试清理。")
            ),
            true,
            Some(NoticeAction::RetryTagCleanup {
                library_root: library_root.to_path_buf(),
                name: name.to_string(),
                delete_id,
            }),
        );
    }

    /// 重建同名标签或开始新的同名删除：立即撤掉过期的失败卡与重试按钮。
    pub(crate) fn cancel_tag_cleanup_for_tag(&mut self, name: &str) {
        let Some(root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let Some(normalized) = normalize_tag_name(name) else {
            return;
        };
        self.tag_cleanup.cancel_for_tag(&root, &normalized);
        let keys: Vec<String> = self
            .notices
            .cards
            .iter()
            .filter(|card| match &card.action {
                Some(NoticeAction::RetryTagCleanup {
                    library_root,
                    name: card_name,
                    ..
                }) => {
                    library_root == &root
                        && normalize_tag_name(card_name).as_deref()
                            == Some(normalized.as_str())
                }
                _ => false,
            })
            .map(|card| card.key.clone())
            .collect();
        for key in keys {
            self.notices.remove_card(&key);
        }
    }

    /// 切库：旧库清理资格全部作废，旧重试卡与按钮立即撤下。
    pub(crate) fn invalidate_tag_cleanups_for_library_switch(&mut self) {
        self.tag_cleanup.clear();
        let keys: Vec<String> = self
            .notices
            .cards
            .iter()
            .filter(|card| matches!(card.action, Some(NoticeAction::RetryTagCleanup { .. })))
            .map(|card| card.key.clone())
            .collect();
        for key in keys {
            self.notices.remove_card(&key);
        }
    }

    /// 点击「重试清理」：仅当前库、当前仍有效的同一次删除才发送后台任务。
    pub(crate) fn retry_tag_cleanup_action(
        &mut self,
        library_root: std::path::PathBuf,
        name: String,
        delete_id: u64,
    ) -> bool {
        let valid = {
            let current_root = self.lib.as_ref().map(|lib| lib.root.as_path());
            self.tag_cleanup.reply_is_current(
                current_root,
                &library_root,
                &name,
                delete_id,
            )
        };
        if !valid {
            return false;
        }
        self.bg.send(crate::bg::Job::ExternalFolderTagCleanup {
            library_root,
            name,
            delete_id,
        });
        self.show_notice(crate::i18n::t("正在重试清理外部标签关联…").into());
        true
    }
}
