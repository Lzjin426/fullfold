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
                    self.library_generation = self.library_generation.wrapping_add(1).max(1);
                    #[cfg(not(target_family = "wasm"))]
                    self.tag_cleanups.clear();
                    #[cfg(not(target_family = "wasm"))]
                    self.eagle.clear();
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
                self.library_generation = self.library_generation.wrapping_add(1).max(1);
                #[cfg(not(target_family = "wasm"))]
                self.tag_cleanups.clear();
                #[cfg(not(target_family = "wasm"))]
                self.eagle.clear();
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
            Job::ApplePhotosImportedIds { library_root, generation } => {
                let prefix = fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX;
                let result = match &self.backend {
                    Some(b) if b.info().root == library_root => {
                        b.source_paths_with_prefix(prefix).map_err(err).map(|paths| {
                            paths
                                .into_iter()
                                .filter_map(|p| {
                                    fullfold_core::apple_photos::apple_local_id_from_source_path(&p)
                                        .map(str::to_string)
                                })
                                .collect()
                        })
                    }
                    Some(_) => Err(crate::i18n::t("资料库已切换").into()),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ApplePhotosImportedIds { library_root, generation, result });
            }
            Job::Tags(scope) => {
                let r = match &self.backend {
                    Some(b) => b.tags_for(scope).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::Tags(r));
            }
            Job::GalleryDestinations { stamp, request_id } => {
                let result = self.backend.as_ref().filter(|b| backend_library_stamp(b) == stamp)
                    .ok_or_else(|| "资料库已切换".to_string())
                    .and_then(|b| b.folders_for(Some(ScopeFilter::Gallery)).map_err(err));
                let _ = self.tx.send(Msg::GalleryDestinations { stamp, request_id, result });
            }
            Job::QuickJumpDestinations { library_stamp, request_id } => {
                let result = self.backend.as_ref()
                    .filter(|b| backend_library_stamp(b) == library_stamp)
                    .ok_or_else(|| crate::i18n::t("资料库已切换").to_string())
                    .and_then(|b| crate::state::quick_jump::collect_jump_destinations(b.as_ref()));
                let _ = self.tx.send(Msg::QuickJumpDestinations { library_stamp, request_id, result });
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
            Job::SearchPreviewDetail { id, library_gen, request_id } => {
                let result = match &self.backend {
                    Some(b) => b.item(&id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::SearchPreviewDetail { id, library_gen, request_id, result });
            }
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
            Job::PatchMediaNotes {
                id,
                library_gen,
                target,
                request_id,
                op,
            } => {
                let result = if library_gen != self.library_generation {
                    Err(crate::i18n::t("资料库已切换，旧标注请求已忽略").to_string())
                } else {
                    match &self.backend {
                        Some(b) => crate::bg::media_notes_ops::run_media_notes_op_with_capture(
                            b.as_ref(),
                            &id,
                            &op,
                        ),
                        None => Err(crate::i18n::t("尚未打开储存库").into()),
                    }
                };
                let result = match result {
                    Ok((item, capture)) => {
                        if let crate::state::media_notes_queue::MediaNotesOpCapture::Delete(snapshot) =
                            capture
                        {
                            let _ = self.tx.send(Msg::MediaNotesDeleteCaptured {
                                id: id.clone(),
                                library_gen,
                                target: target.clone(),
                                request_id,
                                snapshot,
                            });
                        }
                        Ok(item)
                    }
                    Err(error) => Err(error),
                };
                let _ = self.tx.send(Msg::MediaNotesPatched {
                    id,
                    library_gen,
                    target,
                    request_id,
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
            Job::RateSelection {
                library_gen,
                request_id,
                ids,
                rating,
            } => {
                let result = if library_gen != self.library_generation {
                    Err(crate::i18n::t("资料库已切换，未写入").to_string())
                } else {
                    match &self.backend {
                        Some(b) => Ok(b.set_rating_reported(&ids, rating)),
                        None => Err(crate::i18n::t("尚未打开储存库").into()),
                    }
                };
                let _ = self.tx.send(Msg::RatingSaved {
                    library_gen,
                    request_id,
                    result,
                });
            }
            Job::RefreshRatings {
                library_gen,
                request_id,
                ids,
            } => {
                let result = if library_gen != self.library_generation {
                    Err(crate::i18n::t("资料库已切换，已忽略旧结果").to_string())
                } else {
                    match &self.backend {
                        Some(b) => Ok(ids
                            .iter()
                            .map(|id| (id.clone(), b.item(id).ok()))
                            .collect::<Vec<_>>()),
                        None => Err(crate::i18n::t("尚未打开储存库").into()),
                    }
                };
                let _ = self.tx.send(Msg::RatingsRefreshed {
                    library_gen,
                    request_id,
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
            Job::TrashTracked { ids, request_id } => {
                self.run_tracked_trash_op(false, ids, request_id);
            }
            Job::RestoreTracked { ids, request_id } => {
                self.run_tracked_trash_op(true, ids, request_id);
            }
            Job::Purge(ids) => {
                let (library_root, deleted, failed, error) = match &self.backend {
                    Some(b) => {
                        let root = b.info().root;
                        match b.purge_outcome(&ids) {
                            Ok(outcome) => (root, outcome.deleted, outcome.failed, outcome.error),
                            Err(e) => (root, Vec::new(), ids.len(), Some(err(e))),
                        }
                    }
                    None => (
                        PathBuf::new(),
                        Vec::new(),
                        ids.len(),
                        Some(crate::i18n::t("尚未打开储存库").into()),
                    ),
                };
                let _ = self.tx.send(Msg::TrashOpDone {
                    empty_trash: false,
                    library_root,
                    deleted,
                    failed,
                    error,
                });
            }
            Job::EmptyTrash { stamp, request_id, expected } => {
                self.review_trash(stamp, request_id, expected);
            }
            Job::RestoreAll { stamp, request_id } => {
                let ids = self.backend.as_ref()
                    .filter(|b| backend_library_stamp(b) == stamp)
                    .ok_or_else(|| "资料库已切换".to_string())
                    .and_then(|b| b.trash_snapshot().map_err(err));
                match ids {
                    Ok(items) => self.run_tracked_trash_op(true, items.into_keys().collect(), request_id),
                    Err(error) => {
                        let _ = self.tx.send(Msg::TrashRestoreDone {
                            what: "restore", library_stamp: stamp, request_id,
                            succeeded: Vec::new(), failed: 0, error: Some(error),
                        });
                    }
                }
            }
            Job::CreateFolder {
                name,
                parent,
                scope,
            } => {
                let (library_root, result) = match &self.backend {
                    Some(b) => (
                        b.info().root,
                        b.create_folder_in(&name, parent.as_ref(), scope).map_err(err),
                    ),
                    None => (PathBuf::new(), Err(crate::i18n::t("尚未打开库").into())),
                };
                let _ = self.tx.send(Msg::FolderCreated {
                    library_root,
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
            Job::SetFolderStyle { id, icon, color } => {
                let result = match &self.backend {
                    Some(b) => b.set_folder_style(&id, icon.as_ref(), color.as_deref()).map(|_| ()).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone { what: "set_folder_style", result });
            }
            Job::SetTagStyle { name, scope, icon, color } => {
                let result = match &self.backend {
                    Some(b) => b.set_tag_style(&name, scope, icon.as_ref(), color.as_deref()).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::OpDone { what: "set_tag_style", result });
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
            Job::DeleteEmptyFolder { id, library_root } => {
                let result = match &self.backend {
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                    Some(b) if b.info().root != library_root => {
                        Err(crate::i18n::t("已切换资料库，无法撤回该文件夹").into())
                    }
                    Some(b) => b.delete_empty_folder(&id).map_err(err),
                };
                let _ = self.tx.send(Msg::FolderUndoDone {
                    id,
                    library_root,
                    result,
                });
            }
            Job::PatchTagBatch { batch_id, library_root, entries } => {
                self.run_patch_tag_batch(batch_id, library_root, entries);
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
                    Some(b) => b
                        .restore_adopted_image(&article_id, &dest, &item_id)
                        .map_err(err),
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
            Job::ClipImagesPage {
                library_gen,
                request_id,
                offset,
                limit,
                reset_unreadable_cursor,
            } => {
                let result = match &self.backend {
                    Some(b) => b
                        .clip_images_page_with_reset(offset, limit, reset_unreadable_cursor)
                        .map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ClipImagesPage {
                    library_gen,
                    request_id,
                    offset,
                    result,
                });
            }
            Job::ClipImagesBackfill {
                library_gen,
                request_id,
                limit,
            } => {
                let result = match &self.backend {
                    Some(b) => b.clip_images_backfill_step(limit).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ClipImagesBackfill {
                    library_gen,
                    request_id,
                    result,
                });
            }
            Job::ClipImagesRetryUnreadable {
                library_gen,
                request_id,
                limit,
            } => {
                let result = match &self.backend {
                    Some(b) => b.clip_images_retry_unreadable_step(limit).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ClipImagesRetryUnreadable {
                    library_gen,
                    request_id,
                    result,
                });
            }
            Job::ClipImageThumb {
                source,
                px,
                generation,
                request_id,
            } => {
                let result = match &self.backend {
                    Some(b) => b.quiet_thumbnail(&source, px).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ClipImageThumb {
                    source,
                    px,
                    generation,
                    request_id,
                    result,
                });
            }
            Job::ItemSources {
                library_gen,
                item_id,
                source_seq,
            } => {
                let result = match &self.backend {
                    Some(b) => b.item_sources(&item_id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ItemSources {
                    library_gen,
                    item_id,
                    source_seq,
                    result,
                });
            }
            Job::AdoptClipImages {
                library_gen,
                batch_id,
                targets,
            } => {
                let result = match &self.backend {
                    Some(b) => b.adopt_article_images(&targets).map_err(err),
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                let _ = self.tx.send(Msg::ClipImagesAdopted {
                    library_gen,
                    batch_id,
                    result,
                });
            }
            Job::ImportInto {
                sources,
                folder,
                cancel,
                external_tags,
                eagle_checks,
            } => match &self.backend {
                Some(b) => {
                    #[allow(unused_mut)]
                    let mut sources = sources;
                    #[cfg(not(target_family = "wasm"))]
                    match super::external_search_ops::validate_eagle_import_sources(sources, &eagle_checks) {
                        Ok(validated) => sources = validated,
                        Err(message) => {
                            let _ = self.tx.send(Msg::ImportDone(Err(crate::i18n::tf(
                                "Eagle 原图校验失败，未导入：{message}",
                                &[("message", message)],
                            ))));
                            return;
                        }
                    }
                    #[cfg(target_family = "wasm")]
                    let _ = eagle_checks;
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
            Job::Thumb { id, px, generation } => {
                let result = match &self.backend {
                    Some(b) => {
                        let thumb = b.thumbnail(&id, px).map_err(err);
                        #[cfg(not(target_family = "wasm"))]
                        let thumb = thumb.map(|path| article_card_cover(b, &id, px, &path));
                        thumb
                    }
                    None => Err(crate::i18n::t("尚未打开储存库").into()),
                };
                #[cfg(not(target_family = "wasm"))]
                if let (Ok(path), Some((root, library_id, source))) = (&result, self.backend.as_ref().and_then(|b| thumb_hint_source(b, &id))) {
                    crate::state::thumb_cache::write_thumb_hint(path, &root, &library_id, &id, px, &source);
                }
                let _ = self.tx.send(Msg::Thumb { id, px, generation, path: result });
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
