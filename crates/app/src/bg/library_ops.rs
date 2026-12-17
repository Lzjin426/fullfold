//! Background library ops.

use super::*;

impl Worker {
    pub(super) fn run_library_ops(&mut self, job: Job) {
        match job {
            #[cfg(not(target_family = "wasm"))]
            Job::Open { path } => match Fullfold::open(&path) {
                Ok(core) => {
                    let shared: SharedBackend = Arc::new(core);
                    self.set_backend(shared.clone());
                    #[cfg(not(target_family = "wasm"))]
                    self.tag_cleanups.clear();
                    let _ = self.tx.send(Msg::Opened(Ok(shared.info())));
                }
                Err(e) => {
                    let _ = self.tx.send(Msg::Opened(Err(err(e))));
                }
            },
            #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
            Job::SeedDevSamples { ffmpeg } => {
                let result = match &self.backend {
                    Some(backend) => backend
                        .dev_samples_seed(ffmpeg.as_deref())
                        .map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::DevSamples(result));
            }
            Job::SetFake => {
                #[cfg(not(target_family = "wasm"))]
                let fake: SharedBackend = Arc::new(FakeBackend::new_seeded(10_000));
                #[cfg(target_family = "wasm")]
                let fake: SharedBackend = Arc::new(crate::web_demo::DemoBackend::new());
                self.set_backend(fake.clone());
                #[cfg(not(target_family = "wasm"))]
                self.tag_cleanups.clear();
                let _ = self.tx.send(Msg::Opened(Ok(fake.info())));
            }
            Job::Query {
                generation,
                filter,
                sort,
            } => {
                let page = match &self.backend {
                    Some(b) => b.query(&filter, sort, 0, 50_000).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::Query { generation, page });
            }
            Job::Counts(scope) => {
                let r = match &self.backend {
                    Some(b) => b.counts_for(scope).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::Counts(r));
            }
            Job::Tags(scope) => {
                let r = match &self.backend {
                    Some(b) => b.tags_for(scope).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::Tags(r));
            }
            Job::Folders(scope) => {
                let r = match &self.backend {
                    Some(b) => b.folders_for(scope).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::Folders(r));
            }
            Job::Item { id, want_exif } => match &self.backend {
                Some(b) => {
                    let item = b.item(&id).map_err(err);
                    let exif = if want_exif {
                        Some(b.exif(&id).map_err(err))
                    } else {
                        None
                    };
                    let _ = self.tx.send(Msg::Item { id, item, exif });
                }
                None => {
                    let _ = self.tx.send(Msg::Item {
                        id,
                        item: Err(crate::i18n::t("尚未打开储存库").into()),
                        exif: None,
                    });
                }
            },
            Job::Items(ids) => {
                let mut out = Vec::new();
                if let Some(b) = &self.backend {
                    for id in ids {
                        if let Ok(item) = b.item(&id) {
                            out.push(item);
                        }
                    }
                }
                let _ = self.tx.send(Msg::Items(out));
            }
            Job::Patch { id, patch } => {
                // 记下补丁前的高亮：Quiet 批注同步据此识别新增 / 修改 / 删除。
                let prev_highlights = self
                    .backend
                    .as_ref()
                    .and_then(|b| b.item(&id).ok())
                    .map(|item| item.highlights)
                    .unwrap_or_default();
                let result = match &self.backend {
                    Some(b) => b.patch(&id, &patch).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::Patched {
                    id,
                    prev_highlights,
                    result,
                });
            }
            Job::PatchMany { ids, patch } => {
                let result = match &self.backend {
                    Some(b) => b.patch_many(&ids, &patch).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "patch_many",
                    result,
                });
            }
            Job::Trash(ids) => {
                let result = match &self.backend {
                    Some(b) => b.trash(&ids).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "trash",
                    result,
                });
            }
            Job::Restore(ids) => {
                let result = match &self.backend {
                    Some(b) => b.restore(&ids).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "restore",
                    result,
                });
            }
            Job::Purge(ids) => {
                let result = match &self.backend {
                    Some(b) => b.purge(&ids).map(|_| ()).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "purge",
                    result,
                });
            }
            Job::EmptyTrash => {
                let result = match &self.backend {
                    Some(b) => b.empty_trash().map(|_| ()).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "empty_trash",
                    result,
                });
            }
            Job::CreateFolder {
                name,
                parent,
                scope,
            } => {
                let result = match &self.backend {
                    Some(b) => b
                        .create_folder_in(&name, parent.as_ref(), scope)
                        .map(|_| ())
                        .map_err(err),
                    None => Err(crate::i18n::t("尚未打开库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "create_folder",
                    result,
                });
            }
            Job::CreateTag { name, scope } => {
                match &self.backend {
                    Some(b) => {
                        #[cfg(not(target_family = "wasm"))]
                        let prepared = super::external_tag_ops::purge_stale_tag_before_create(
                            b.as_ref(),
                            &name,
                            scope,
                        );
                        #[cfg(target_family = "wasm")]
                        let prepared: std::result::Result<(), String> = Ok(());
                        match prepared {
                            Ok(()) => {
                                let result = b.create_tag(&name, scope).map(|_| ()).map_err(err);
                                #[cfg(not(target_family = "wasm"))]
                                if result.is_ok() && scope == ScopeFilter::Gallery {
                                    self.tag_cleanups.cancel_for_tag(&b.info().root, &name);
                                }
                                let _ = self.tx.send(Msg::OpDone {
                                    what: "create_tag",
                                    result,
                                });
                            }
                            Err(e) => {
                                // 区分「旧关联清理失败、主库尚未新建」与普通新建失败，
                                // 不假报成功，也不改写损坏的外部标签文件。
                                let _ = self.tx.send(Msg::OpDone {
                                    what: "create_tag_cleanup",
                                    result: Err(e),
                                });
                            }
                        }
                    }
                    None => {
                        let _ = self.tx.send(Msg::OpDone {
                            what: "create_tag",
                            result: Err(crate::i18n::t("尚未打开库").into()),
                        });
                    }
                }
            }
            Job::DeleteTag { name, scope } => {
                match &self.backend {
                    Some(b) => {
                        #[cfg(not(target_family = "wasm"))]
                        let gallery_delete = if scope == ScopeFilter::Gallery {
                            self.tag_cleanups.begin_gallery_delete(&b.info().root, &name).map(
                                |(normalized, delete_id)| {
                                    (b.info().root.clone(), normalized, delete_id)
                                },
                            )
                        } else {
                            None
                        };
                        #[cfg(not(target_family = "wasm"))]
                        match super::external_tag_ops::delete_tag_with_external_cleanup(
                            b.as_ref(),
                            &name,
                            scope,
                        ) {
                            Ok(super::external_tag_ops::DeleteTagOutcome::Done) => {
                                let _ = self.tx.send(Msg::OpDone {
                                    what: "delete_tag",
                                    result: Ok(()),
                                });
                            }
                            Ok(super::external_tag_ops::DeleteTagOutcome::PartialSuccess(error)) => {
                                if let Some((library_root, normalized, delete_id)) = gallery_delete {
                                    self.tag_cleanups.register_partial(
                                        &library_root,
                                        &normalized,
                                        delete_id,
                                    );
                                    let _ = self.tx.send(Msg::TagDeletePartial {
                                        library_root,
                                        name: normalized,
                                        delete_id,
                                        error,
                                    });
                                } else {
                                    let _ = self.tx.send(Msg::OpDone {
                                        what: "delete_tag",
                                        result: Err(error),
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = self.tx.send(Msg::OpDone {
                                    what: "delete_tag",
                                    result: Err(e),
                                });
                            }
                        }
                        #[cfg(target_family = "wasm")]
                        {
                            let result = b.delete_tag(&name, scope).map_err(err);
                            let _ = self.tx.send(Msg::OpDone {
                                what: "delete_tag",
                                result,
                            });
                        }
                    }
                    None => {
                        let _ = self.tx.send(Msg::OpDone {
                            what: "delete_tag",
                            result: Err(crate::i18n::t("尚未打开库").into()),
                        });
                    }
                }
            }
            Job::RenameFolder { id, name } => {
                let result = match &self.backend {
                    Some(b) => b.rename_folder(&id, &name).map(|_| ()).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "rename_folder",
                    result,
                });
            }
            Job::SetFolderColor { id, color } => {
                let result = match &self.backend {
                    Some(b) => b
                        .set_folder_color(&id, color.as_deref())
                        .map(|_| ())
                        .map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "set_folder_color",
                    result,
                });
            }
            Job::DeleteFolder(id) => {
                let result = match &self.backend {
                    Some(b) => b.delete_folder(&id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "delete_folder",
                    result,
                });
            }
            Job::MoveFolder { id, new_parent } => {
                let result = match &self.backend {
                    Some(b) => b
                        .move_folder(&id, new_parent.as_ref())
                        .map(|_| ())
                        .map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "move_folder",
                    result,
                });
            }
            Job::ArticleImageStatuses {
                library_gen,
                article_id,
                round,
                dests,
            } => {
                let result = match &self.backend {
                    Some(b) => b.article_image_statuses(&article_id, &dests).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ArticleImageStatuses {
                    library_gen,
                    article_id,
                    round,
                    result,
                });
            }
            Job::AdoptArticleImage {
                library_gen,
                request_id,
                article_id,
                dest,
            } => {
                let result = match &self.backend {
                    Some(b) => b.adopt_article_image(&article_id, &dest).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ArticleImageAdopted {
                    library_gen,
                    request_id,
                    article_id,
                    dest,
                    copy: false,
                    result,
                });
            }
            Job::SaveArticleImageCopy {
                library_gen,
                request_id,
                article_id,
                dest,
            } => {
                let result = match &self.backend {
                    Some(b) => b.save_article_image_copy(&article_id, &dest).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ArticleImageAdopted {
                    library_gen,
                    request_id,
                    article_id,
                    dest,
                    copy: true,
                    result,
                });
            }
            Job::RestoreAdoptedImage {
                library_gen,
                request_id,
                article_id,
                dest,
                item_id,
            } => {
                let result = match &self.backend {
                    Some(b) => b.restore(std::slice::from_ref(&item_id)).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ArticleImageRestored {
                    library_gen,
                    request_id,
                    article_id,
                    dest,
                    item_id,
                    result,
                });
            }
            Job::ImportInto {
                sources,
                folder,
                cancel,
                external_tags,
            } => match &self.backend {
                Some(b) => {
                    #[allow(unused_mut)]
                    let mut sources = sources;
                    #[cfg(not(target_family = "wasm"))]
                    if let Some(ctx) = external_tags {
                        let tags_by_path = super::external_search_ops::resolve_external_import_tags(
                            &ctx.library_root,
                            &ctx.entries,
                        );
                        if !tags_by_path.is_empty() {
                            sources = sources
                                .into_iter()
                                .map(|source| match source {
                                    ImportSource::Paths(paths) if paths.len() == 1 => {
                                        let path = paths.into_iter().next().unwrap();
                                        match tags_by_path.get(&path) {
                                            Some(tags) => ImportSource::TaggedPath {
                                                path,
                                                tags: tags.clone(),
                                            },
                                            None => ImportSource::Paths(vec![path]),
                                        }
                                    }
                                    other => other,
                                })
                                .collect();
                        }
                    }
                    #[cfg(target_family = "wasm")]
                    let _ = external_tags;
                    let tx = self.tx.clone();
                    let mut progress = |p: ImportProgress| {
                        let _ = tx.send(Msg::ImportProgress(p));
                    };
                    let result = b
                        .import_cancelable(sources, &cancel, &mut progress)
                        .map_err(err);
                    if let (Ok(report), Some(fid)) = (&result, folder) {
                        if !report.imported_ids.is_empty() {
                            let patch = Patch {
                                add_folders: vec![fid],
                                ..Default::default()
                            };
                            let _ = b.patch_many(&report.imported_ids, &patch);
                        }
                    }
                    let _ = self.tx.send(Msg::ImportDone(result));
                }
                None => {
                    let _ = self.tx.send(Msg::ImportDone(Err(crate::i18n::t("尚未打开储存库").into())));
                }
            },
            Job::CacheUsage => {
                let result = match &self.backend {
                    Some(b) => b.cache_usage().map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").to_string()),
                };
                let _ = self.tx.send(Msg::CacheUsage(result));
            }
            Job::ClearCache => {
                let result = match &self.backend {
                    Some(b) => b.clear_cache().map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").to_string()),
                };
                let _ = self.tx.send(Msg::CacheCleared(result));
            }
            Job::Thumb { id, px } => {
                let result = match &self.backend {
                    Some(b) => {
                        let thumb = b.thumbnail(&id, px).map_err(err);
                        #[cfg(not(target_family = "wasm"))]
                        let thumb = thumb.map(|path| article_card_cover(b, &id, px, &path));
                        thumb
                    }
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::Thumb {
                    id,
                    px,
                    path: result,
                });
            }
            Job::OriginalForDrag(id, reply) => {
                let path = self.backend.as_ref().and_then(|backend| backend.original_path(&id).ok());
                let _ = reply.try_send(path);
            }
            Job::OriginalForPreview(id) => {
                let result = match &self.backend {
                    // 灯箱展示派生 PNG（SVG/TIFF/BMP/ICO）；复制/导出仍走 original_path。
                    Some(b) => b.preview_path(&id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OriginalPath { id, path: result });
            }
            _ => unreachable!("job dispatched to wrong worker"),
        }
    }
}
