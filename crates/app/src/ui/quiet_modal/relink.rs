//! Quiet 失联重连：重新关联、搜索已有文档与重绑。

use super::*;

impl AppView {
    /// 失联后重新关联：把状态卡切回普通导出表单（新建文档并重建关联）。
    pub fn begin_quiet_relink(&mut self, cx: &mut Context<Self>) {
        let send = {
            let Some(q) = &mut self.quiet_integration.quiet_dialog else {
                return;
            };
            q.linked = None;
            q.lost = false;
            q.relink = true;
            q.error = None;
            q.libraries.clear();
            q.folders.clear();
            q.cli_bin = crate::quiet_cli::find_quiet_bin();
            q.loading_libs = q.cli_bin.is_some();
            if q.cli_bin.is_none() {
                q.error = Some(CLI_MISSING_HELP.to_string());
                false
            } else {
                true
            }
        };
        if send {
            self.bg.send(Job::QuietLoadLibraries);
        }
        cx.notify();
    }

    /// 失联后「重新指定已有文档」：展开搜索框，按标题/正文找回原文档。
    pub fn begin_quiet_link_existing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.link_existing = true;
        q.link_error = None;
        q.relink = true;
        if q.link_input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder("搜索 Quiet 里的文档标题或正文…")
            });
            let sub = cx.subscribe_in(
                &input,
                window,
                |this, ent, ev: &InputEvent, window, cx| {
                    match ev {
                        InputEvent::Change => {
                            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                q.link_query = ent.read(cx).value().to_string();
                            }
                        }
                        InputEvent::PressEnter { .. } => {
                            this.search_quiet_docs(cx);
                        }
                        _ => return,
                    }
                    let _ = window;
                    cx.notify();
                },
            );
            if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                q.link_input = Some((input, sub));
            }
        }
        cx.notify();
    }

    /// 搜索 Quiet 已有文档（失联重连第一步）。
    pub fn search_quiet_docs(&mut self, cx: &mut Context<Self>) {
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
            let query = q.link_query.trim().to_string();
            if query.is_empty() || q.link_loading {
                return None;
            }
            let bin = q.cli_bin.clone()?;
            // 失联重连时文档可能已被移到别的库：走全局搜索；
            // 非失联场景才按当前库收窄。
            let library = if q.lost {
                None
            } else {
                q.linked
                    .as_ref()
                    .map(|d| PathBuf::from(&d.library_path))
                    .filter(|p| !p.as_os_str().is_empty())
                    .or_else(|| {
                        q.libraries
                            .iter()
                            .find(|l| l.name == q.selected_lib)
                            .map(|l| PathBuf::from(&l.path))
                    })
            };
            q.link_loading = true;
            q.link_error = None;
            Some(Job::QuietSearchDocs {
                bin,
                library,
                query,
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
            cx.notify();
        }
    }

    pub fn handle_quiet_docs_found(
        &mut self,
        result: std::result::Result<Vec<crate::quiet_cli::QuietDocHit>, String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.link_loading = false;
        match result {
            Ok(hits) => {
                q.link_error = None;
                q.link_results = hits;
            }
            Err(e) => {
                q.link_error = Some(e);
                q.link_results.clear();
            }
        }
    }

    /// 选中一篇已有文档：直接重绑关联，不动文档内容。
    pub fn link_quiet_doc_hit(
        &mut self,
        hit: crate::quiet_cli::QuietDocHit,
        cx: &mut Context<Self>,
    ) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        // 重绑时把现有带文字批注列为「不推送」：Quiet 里可能已有这些批注，
        // 盲目补推会造成重复评论；之后新增/修改的批注仍会正常同步。
        let existing_notes: Vec<String> = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.ids.first())
            .and_then(|id| {
                self.clip_reader
                    .as_ref()
                    .filter(|clip| clip.item.as_ref().is_some_and(|i| &i.id == id))
                    .and_then(|clip| clip.item.as_ref())
                    .or_else(|| {
                        self.collection
                            .sel_item
                            .as_ref()
                            .filter(|(current, _, _)| current == id)
                            .map(|(_, item, _)| item)
                    })
                    .or_else(|| self.collection.sel_items.iter().find(|item| &item.id == id))
            })
            .map(|item| {
                item.highlights
                    .iter()
                    .filter(|hl| !hl.note.trim().is_empty())
                    .map(|hl| hl.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
            let id = q.ids.first().cloned()?;
            let path = hit.path.replace('\\', "/");
            let library = if path.contains('/') {
                path.split('/').next().unwrap_or_default().to_string()
            } else {
                q.selected_lib.clone()
            };
            // 始终保存真实库根：优先按 path 首段（库名）匹配当前可用库，
            // 同名库时也保留路径，CLI 侧才不会因丢 --library 报 ambiguous。
            let library_path = q
                .libraries
                .iter()
                .find(|l| l.name == library)
                .map(|l| l.path.clone())
                .filter(|p| !p.is_empty())
                .or_else(|| {
                    q.linked
                        .as_ref()
                        .filter(|d| d.library == library && !d.library_path.is_empty())
                        .map(|d| d.library_path.clone())
                })
                .unwrap_or_default();
            q.link_loading = true;
            q.link_error = None;
            Some(Job::QuietLinkDoc {
                id,
                doc: crate::api::QuietDoc {
                    library,
                    library_path,
                    path,
                    last_rev: hit.rev,
                    last_synced_at: now,
                    synced_note_ids: Vec::new(),
                    pending: Vec::new(),
                    pending_remote_rev: String::new(),
                    comment_ids: std::collections::BTreeMap::new(),
                    excluded_note_ids: existing_notes,
                },
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
            cx.notify();
        }
    }

    pub fn handle_quiet_doc_linked(
        &mut self,
        id: ItemId,
        result: std::result::Result<crate::api::Item, String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.link_loading = false;
        match result {
            Ok(item) => {
                q.lost = false;
                q.link_existing = false;
                q.link_results.clear();
                q.link_error = None;
                q.linked = item.quiet_doc.clone();
                self.quiet_integration.quiet_lost.remove(&id);
                self.apply_quiet_doc(&id, item.quiet_doc.clone());
                self.show_notice("已重新关联到 Quiet 文档".to_string());
            }
            Err(e) => q.link_error = Some(e),
        }
    }

}
