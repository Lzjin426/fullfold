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
                id,
                lost,
                version,
                pushed,
                pending: _,
                remote_pending,
                error,
                item,
            } => {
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
                if let Some(err) = error {
                    if self.quiet_integration.quiet_scan_failures.len() < 3 {
                        self.quiet_integration.quiet_scan_failures.push(err.clone());
                    }
                    if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                        if dlg.id == id {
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
                        // 没有新版本也要结束「读取版本列表」转圈（P0：绝不永久 loading）。
                        dlg.settle_sync(None);
                    }
                }
                if version.is_some() {
                    self.quiet_integration.quiet_scan_versions += 1;
                }
                if remote_pending {
                    self.quiet_integration.quiet_scan_remote += 1;
                }
                self.quiet_integration.quiet_scan_pushed += pushed;
            }
            Msg::QuietScanDone { error } => {
                self.quiet_integration.quiet_cli_missing =
                    error.as_deref().is_some_and(|e| e.contains("未找到 Quiet 连接组件"));
                // 版本历史弹窗：无论同步结果如何都必须收掉 loading，出错时显示原因。
                if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                    dlg.settle_sync(error.as_deref());
                }
                let manual = std::mem::take(&mut self.quiet_integration.quiet_manual_sync);
                let versions = std::mem::take(&mut self.quiet_integration.quiet_scan_versions);
                let remote = std::mem::take(&mut self.quiet_integration.quiet_scan_remote);
                let pushed = std::mem::take(&mut self.quiet_integration.quiet_scan_pushed);
                let failures = std::mem::take(&mut self.quiet_integration.quiet_scan_failures);
                match error {
                    Some(e) => self.notify_important(
                        "quiet-sync",
                        "Quiet 同步失败",
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    ),
                    None if !failures.is_empty() => {
                        let first = failures.first().cloned().unwrap_or_default();
                        self.notify_important(
                            "quiet-sync-partial",
                            format!("{} 项 Quiet 同步未完成", failures.len()),
                            first,
                            true,
                            Some(crate::ui::notifications::NoticeAction::OpenConnections),
                        );
                    }
                    None => {
                        if remote > 0 {
                            if manual {
                                self.show_notice(
                                    "Quiet 中有新改动，点「更新到本文」应用".to_string(),
                                );
                            }
                        } else if versions > 0 {
                            self.show_notice(format!("已发现 {versions} 篇有 Quiet 新改动"));
                        } else if manual && pushed > 0 {
                            self.show_notice(format!("已推送 {pushed} 条批注到 Quiet"));
                        } else if manual {
                            self.show_notice("Quiet 已是最新".to_string());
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
                if let Some(item) = item {
                    self.apply_quiet_doc(&id, item.quiet_doc.clone());
                }
                match error {
                    Some(err) => {
                        // 批注没推上不能静默：明确告诉用户原因，并保留待推队列。
                        let detail = if pending > 0 {
                            format!("{err}（{pending} 条批注已保存，下次可重试）")
                        } else {
                            err
                        };
                        self.notify_important(
                            "quiet-push-notes",
                            "批注推送失败",
                            detail,
                            true,
                            Some(crate::ui::notifications::NoticeAction::OpenConnections),
                        );
                    }
                    None if pushed > 0 => {
                        self.show_notice(format!("已同步 {pushed} 条批注到 Quiet"));
                    }
                    None if pending > 0 => {
                        self.show_notice(format!("还有 {pending} 条批注待同步"));
                    }
                    None => {}
                }
            }
            Msg::QuietUnlinked { id, result } => match result {
                Ok(_item) => {
                    self.apply_quiet_doc(&id, None);
                    self.quiet_integration.quiet_lost.remove(&id);
                    self.quiet_integration.quiet_remote_dismissed.remove(&id);
                    self.show_notice("已解除 Quiet 关联（Quiet 文档与已存版本保留）".into());
                }
                Err(e) => self.notify_important("quiet-unlink", "解除关联失败", e, true, None),
            },
            Msg::QuietVersions { id, result } => self.handle_quiet_versions(id, result),
            Msg::QuietVersionContent { id, file, result } => {
                self.handle_quiet_version_content(id, file, result);
            }
            Msg::QuietVersionRestored { id, result } => match result {
                Ok(_) => {
                    self.show_notice("已用该版本恢复 Quiet 正文".to_string());
                    // 恢复会清掉待应用标记：重读条目让阅读器顶条与状态卡同步收敛。
                    self.bg.send(Job::Item {
                        id: id.clone(),
                        want_exif: false,
                    });
                    if self
                        .quiet_integration
                        .quiet_versions
                        .as_ref()
                        .is_some_and(|dlg| dlg.id == id)
                    {
                        self.bg.send(Job::QuietVersions(id));
                    }
                }
                Err(e) => {
                    if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
                        dlg.restoring = false;
                    }
                    self.notify_important(
                        "quiet-version-restore",
                        "恢复正文失败",
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    );
                }
            },
            Msg::QuietRemoteApplied { id, result } => match result {
                Ok(outcome) => {
                    self.quiet_integration.quiet_remote_dismissed.remove(&id);
                    self.quiet_integration.quiet_lost.remove(&id);
                    self.apply_quiet_doc(&id, outcome.item.quiet_doc.clone());
                    if let Some((current, item, _)) = &mut self.collection.sel_item {
                        if current == &id {
                            *item = outcome.item.clone();
                        }
                    }
                    self.show_notice(
                        "已将 Quiet 最新内容更新到本文（旧正文已备份到版本历史）".to_string(),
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
                }
                Err(e) => self.notify_important(
                    "quiet-apply-remote",
                    "更新到本文失败",
                    e,
                    true,
                    Some(crate::ui::notifications::NoticeAction::OpenConnections),
                ),
            },
            _ => unreachable!("message dispatched to wrong handler"),
        }
        let _ = cx;
    }
}
