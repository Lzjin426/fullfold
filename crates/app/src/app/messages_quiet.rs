//! Quiet 同步相关消息处理（从 `messages_activity` 拆出，保持单文件体量可控）。

use crate::*;

impl AppView {
    pub(crate) fn handle_quiet_activity_message(
        &mut self,
        msg: Msg,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match msg {
            Msg::QuietSyncItem {
                sync_gen,
                manual,
                id,
                lost,
                version,
                pushed,
                pending: _,
                remote_pending,
                error,
                item,
            } => {
                let item_changed = item.is_some();
                if lost {
                    self.quiet_integration.quiet_lost.insert(id.clone());
                } else {
                    self.quiet_integration.quiet_lost.remove(&id);
                }
                if let Some(item) = item {
                    self.apply_quiet_doc(&id, item.quiet_doc.clone());
                    if !remote_pending {
                        // 待应用改动已消失（已应用或 Quiet 撤销了改动作）：解除「忽略」。
                        self.quiet_integration.quiet_remote_dismissed.remove(&id);
                    }
                }
                self.quiet_integration.record_sync_item(
                    sync_gen,
                    manual,
                    version.is_some(),
                    remote_pending,
                    pushed,
                    error.as_deref(),
                );
                if let Some(err) = error {
                    if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                        if dlg.id == id && dlg.matches_sync(sync_gen, manual) {
                            dlg.error = Some(err);
                        }
                    }
                }
                if self
                    .quiet_integration
                    .quiet_versions
                    .as_ref()
                    .is_some_and(|dlg| dlg.id == id)
                {
                    if version.is_some() {
                        self.bg.send(Job::QuietVersions(id.clone()));
                    } else if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                        // 只响应对应手动同步的回包，绝不被并发自动扫描提前关掉转圈。
                        dlg.settle_sync_for(sync_gen, manual, None);
                    }
                }
                if item_changed {
                    cloud_note_local_change!(self, cx);
                }
            }
            Msg::QuietScanDone {
                sync_gen,
                manual,
                error,
            } => {
                self.quiet_integration.quiet_cli_missing =
                    error.as_deref().is_some_and(|e| e.contains(crate::i18n::t("未找到 Quiet 连接组件")));
                // 版本历史弹窗：只响应对应手动同步代次，并发自动扫描绝不提前收掉 loading。
                if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                    dlg.settle_sync_for(sync_gen, manual, error.as_deref());
                }
                let (run, active_manual) = self.quiet_integration.finish_sync(sync_gen, manual);
                match error {
                    Some(e) => self.notify_important(
                        "quiet-sync",
                        crate::i18n::t("Quiet 同步失败"),
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    ),
                    None if !run.failures.is_empty() => {
                        let first = run.failures.first().cloned().unwrap_or_default();
                        self.notify_important(
                            "quiet-sync-partial",
                            crate::i18n::tf("{} 项 Quiet 同步未完成", &[("0", format!("{}", run.failures.len()))]),
                            first,
                            true,
                            Some(crate::ui::notifications::NoticeAction::OpenConnections),
                        );
                    }
                    None => {
                        if run.remote > 0 {
                            if active_manual {
                                self.show_notice(
                                    crate::i18n::t("Quiet 中有新改动，点「更新到本文」应用").to_string(),
                                );
                            }
                        } else if run.versions > 0 {
                            self.show_notice(crate::i18n::tf("已发现 {} 篇有 Quiet 新改动", &[("0", format!("{}", run.versions))]));
                        } else if active_manual && run.pushed > 0 {
                            self.show_notice(crate::i18n::tf("已推送 {} 条批注到 Quiet", &[("0", format!("{}", run.pushed))]));
                        } else if active_manual {
                            self.show_notice(crate::i18n::t("Quiet 已是最新").to_string());
                        }
                    }
                }
            }
            Msg::QuietNotesPushed {
                id,
                pushed,
                pending,
                error,
                item,
            } => {
                let changed = item.is_some() || (error.is_none() && pushed > 0);
                if let Some(item) = item {
                    self.apply_quiet_doc(&id, item.quiet_doc.clone());
                }
                match error {
                    Some(err) => {
                        // 批注没推上不能静默：明确告诉用户原因，并保留待推队列。
                        let detail = if pending > 0 {
                            crate::i18n::tf("{err}（{pending} 条批注已保存，下次可重试）", &[("err", format!("{}", err)), ("pending", format!("{}", pending))])
                        } else {
                            err
                        };
                        self.notify_important(
                            "quiet-push-notes",
                            crate::i18n::t("批注推送失败"),
                            detail,
                            true,
                            Some(crate::ui::notifications::NoticeAction::OpenConnections),
                        );
                    }
                    None if pushed > 0 => {
                        self.show_notice(crate::i18n::tf("已同步 {pushed} 条批注到 Quiet", &[("pushed", format!("{}", pushed))]));
                    }
                    None if pending > 0 => {
                        self.show_notice(crate::i18n::tf("还有 {pending} 条批注待同步", &[("pending", format!("{}", pending))]));
                    }
                    None => {}
                }
                if changed {
                    cloud_note_local_change!(self, cx);
                }
            }
            Msg::QuietUnlinked { id, result } => match result {
                Ok(_item) => {
                    self.apply_quiet_doc(&id, None);
                    self.quiet_integration.clear_item_sync_status(&id);
                    self.show_notice(crate::i18n::t("已解除 Quiet 关联（Quiet 文档与已存版本保留）").into());
                    cloud_note_local_change!(self, cx);
                }
                Err(e) => self.notify_important("quiet-unlink", crate::i18n::t("解除关联失败"), e, true, None),
            },
            Msg::QuietVersions { id, result } => self.handle_quiet_versions(id, result),
            Msg::QuietVersionContent { id, file, result } => {
                self.handle_quiet_version_content(id, file, result);
            }
            Msg::QuietVersionRestored { id, result } => match result {
                Ok(outcome) => {
                    self.quiet_integration.clear_item_sync_status(&id);
                    self.apply_quiet_doc(&id, outcome.item.quiet_doc.clone());
                    if let Some((current, item, _)) = &mut self.collection.sel_item {
                        if current == &id {
                            *item = outcome.item.clone();
                        }
                    }
                    if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                        if dlg.id == id {
                            dlg.restoring = false;
                            dlg.confirm_restore = false;
                        }
                    }
                    self.show_notice(
                        crate::i18n::t("已用该版本恢复 Quiet 与本文正文（旧正文已备份到版本历史）").to_string(),
                    );
                    if self
                        .quiet_integration
                        .quiet_versions
                        .as_ref()
                        .is_some_and(|dlg| dlg.id == id)
                    {
                        self.bg.send(Job::QuietVersions(id.clone()));
                    }
                    if self
                        .clip_reader
                        .as_ref()
                        .is_some_and(|clip| clip.id == id)
                    {
                        // 两端正文与高亮重锚都已落盘：整篇重读，刷新当前阅读器。
                        self.bg.send(Job::ArticleFull(id));
                    }
                    let _ = outcome.backup;
                    cloud_note_local_change!(self, cx);
                }
                Err(e) => {
                    if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                        if dlg.id == id {
                            dlg.restoring = false;
                        }
                    }
                    self.notify_important(
                        "quiet-version-restore",
                        crate::i18n::t("恢复正文失败"),
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    );
                }
            },
            Msg::QuietRemoteApplied { id, result } => {
                if self.quiet_integration.quiet_applying_id.as_ref() == Some(&id) {
                    self.quiet_integration.quiet_applying_id = None;
                }
                match result {
                    Ok(outcome) => {
                        self.quiet_integration.clear_item_sync_status(&id);
                        self.apply_quiet_doc(&id, outcome.item.quiet_doc.clone());
                        if let Some((current, item, _)) = &mut self.collection.sel_item {
                            if current == &id {
                                *item = outcome.item.clone();
                            }
                        }
                        self.show_notice(
                            crate::i18n::t("已将 Quiet 最新内容更新到本文（旧正文已备份到版本历史）").to_string(),
                        );
                        if self
                            .quiet_integration
                            .quiet_versions
                            .as_ref()
                            .is_some_and(|dlg| dlg.id == id)
                        {
                            self.bg.send(Job::QuietVersions(id.clone()));
                        }
                        if self
                            .clip_reader
                            .as_ref()
                            .is_some_and(|clip| clip.id == id)
                        {
                            // 正文与高亮重锚都已落盘：整篇重读，刷新当前阅读器。
                            self.bg.send(Job::ArticleFull(id.clone()));
                        }
                        let _ = outcome.backup;
                        cloud_note_local_change!(self, cx);
                    }
                    Err(e) => self.notify_important(
                        "quiet-apply-remote",
                        crate::i18n::t("更新到本文失败"),
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    ),
                }
            }
            _ => unreachable!("message dispatched to wrong handler"),
        }
        // 头部提示条（失联 / 推送失败 / 新改动）位于正文 TextView 首个插件块内，
        // Quiet 状态变化后同步刷新正文视图，避免提示条滞留或延迟出现。
        self.notify_reader_text_view(cx);
    }
}
