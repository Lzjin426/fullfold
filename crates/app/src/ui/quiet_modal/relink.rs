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
                q.error = Some(cli_missing_help().to_string());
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
        let need_libs = {
            let Some(q) = &mut self.quiet_integration.quiet_dialog else {
                return;
            };
            q.link_existing = true;
            q.link_error = None;
            q.link_ambiguous = None;
            q.relink = true;
            let need = q.libraries.is_empty() && q.cli_bin.is_some();
            if q.link_input.is_none() {
                let input = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(crate::i18n::t("搜索 Quiet 里的文档标题或正文…"))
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
                                if this.window_controls.ime_key_consumed.get() {
                                    return;
                                }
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
            need
        };
        if need_libs {
            self.bg.send(Job::QuietLoadLibraries);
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
                            .find(|l| {
                                !q.selected_lib_path.is_empty()
                                    && library_key(l) == q.selected_lib_path
                            })
                            .or_else(|| q.libraries.iter().find(|l| l.name == q.selected_lib))
                            .map(|l| PathBuf::from(&l.path))
                    })
            };
            q.link_loading = true;
            q.link_error = None;
            q.link_ambiguous = None;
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
    /// 若检测到多个同名 Quiet 仓库且缺失已保存库根，先引导用户选择目标仓库，绝不盲绑第一个库。
    pub fn link_quiet_doc_hit(
        &mut self,
        hit: crate::quiet_cli::QuietDocHit,
        cx: &mut Context<Self>,
    ) {
        let resolved = self.quiet_integration.quiet_dialog.as_ref().map(|q| {
            let path = hit.path.replace('\\', "/");
            let library = if path.contains('/') {
                path.split('/').next().unwrap_or_default().to_string()
            } else {
                q.selected_lib.clone()
            };
            let saved_root = q
                .linked
                .as_ref()
                .filter(|d| d.library == library && !d.library_path.is_empty())
                .map(|d| d.library_path.as_str());
            (
                library.clone(),
                crate::bg::quiet_sync::resolve_relink_library_root(
                    &q.libraries,
                    &library,
                    saved_root,
                ),
            )
        });
        let Some((library, outcome)) = resolved else {
            return;
        };
        match outcome {
            Ok(library_root) => {
                self.link_quiet_doc_hit_with_root(hit, library_root.unwrap_or_default(), cx);
            }
            Err(candidates) => {
                if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                    q.link_ambiguous = Some((hit, candidates));
                    q.link_error = Some(crate::i18n::tf("检测到多个名为「{library}」的 Quiet 仓库，请选择该文档所在的仓库：", &[("library", format!("{}", library))]));
                }
                cx.notify();
            }
        }
    }

    /// 明确指定目标仓库路径后执行重绑关联。
    pub fn link_quiet_doc_hit_with_root(
        &mut self,
        hit: crate::quiet_cli::QuietDocHit,
        library_path: String,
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
            q.link_ambiguous = None;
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
        cx: &mut Context<Self>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.link_loading = false;
        let item = match result {
            Ok(item) => {
                q.lost = false;
                q.link_existing = false;
                q.link_results.clear();
                q.link_error = None;
                q.link_ambiguous = None;
                q.linked = item.quiet_doc.clone();
                item
            }
            Err(e) => {
                q.link_error = Some(e);
                return;
            }
        };
        self.quiet_integration.clear_item_sync_status(&id);
        self.apply_quiet_doc(&id, item.quiet_doc.clone());
        self.show_notice(crate::i18n::t("已重新关联到 Quiet 文档").to_string());
        cloud_note_local_change!(self, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        has_duplicate_library_name, pick_default_library_entry, resolve_export_target,
        short_library_suffix, QuietLibrary,
    };

    fn lib(name: &str, path: &str, available: bool) -> QuietLibrary {
        QuietLibrary {
            name: name.to_string(),
            path: path.to_string(),
            is_default: false,
            available,
        }
    }

    #[test]
    fn duplicate_library_names_use_root_key_suffix_and_cli_library() {
        let libs = vec![
            lib("notes", "/Users/alice/work/notes", true),
            lib("notes", "/Users/alice/personal/notes", true),
            lib("solo", "/Users/alice/solo", true),
        ];
        assert!(has_duplicate_library_name(&libs, "notes"));
        assert!(!has_duplicate_library_name(&libs, "solo"));

        // 下拉后缀区分同名库，非同名库不加后缀。
        assert_eq!(
            short_library_suffix(&libs, &libs[0]).as_deref(),
            Some("work/notes")
        );
        assert_eq!(
            short_library_suffix(&libs, &libs[1]).as_deref(),
            Some("personal/notes")
        );
        assert_eq!(short_library_suffix(&libs, &libs[2]), None);

        // 偏好按物理路径精确选中第二个同名库。
        let picked = pick_default_library_entry(&libs, Some("/Users/alice/personal/notes"))
            .expect("应按精确路径选中第二个同名库");
        assert_eq!(picked.path, "/Users/alice/personal/notes");

        // 同名库导出必须传 cli_library = Some(root) 且把 target_in 折算为库内相对路径。
        let (root, cli_lib, target_in) = resolve_export_target(
            &libs,
            "/Users/alice/personal/notes",
            "notes",
            "notes/01-inbox",
        );
        assert_eq!(root.as_deref(), Some(std::path::Path::new("/Users/alice/personal/notes")));
        assert_eq!(cli_lib, root);
        assert_eq!(target_in, "01-inbox");

        // 选库根时库内相对路径为空串（CLI 省略 --in）。
        let (_, cli_lib_root, target_root) = resolve_export_target(
            &libs,
            "/Users/alice/work/notes",
            "notes",
            "notes",
        );
        assert_eq!(cli_lib_root.as_deref(), Some(std::path::Path::new("/Users/alice/work/notes")));
        assert_eq!(target_root, "");

        // 唯一库名走全局模式（不传 cli_library，保留带库名前缀的 target_in）。
        let (solo_root, solo_cli, solo_target) =
            resolve_export_target(&libs, "/Users/alice/solo", "solo", "solo/inbox");
        assert_eq!(solo_root.as_deref(), Some(std::path::Path::new("/Users/alice/solo")));
        assert!(solo_cli.is_none());
        assert_eq!(solo_target, "solo/inbox");
    }

    #[test]
    fn relink_resolution_matches_saved_root_and_refuses_ambiguous_same_name() {
        let libs = vec![
            lib("notes", "/Users/alice/work/notes", true),
            lib("notes", "/Users/alice/personal/notes", true),
            lib("solo", "/Users/alice/solo", true),
        ];
        // 有已保存 library_root：精确命中，不报错。
        let exact = crate::bg::quiet_sync::resolve_relink_library_root(
            &libs,
            "notes",
            Some("/Users/alice/personal/notes"),
        )
        .expect("已有保存路径应精确匹配");
        assert_eq!(exact.as_deref(), Some("/Users/alice/personal/notes"));

        // 缺失保存路径且存在多个同名库：必须返回冲突候选，绝不盲取第一个。
        let err = crate::bg::quiet_sync::resolve_relink_library_root(&libs, "notes", None)
            .expect_err("缺失路径的同名库必须拒绝盲绑");
        assert_eq!(err.len(), 2);

        // 唯一库名：自动解析出库根。
        let unique = crate::bg::quiet_sync::resolve_relink_library_root(&libs, "solo", None)
            .expect("唯一库名应直接命中");
        assert_eq!(unique.as_deref(), Some("/Users/alice/solo"));
    }
}
