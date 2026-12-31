//! Background desktop ops.

use super::*;

impl Worker {
    pub(super) fn run_desktop_ops(&mut self, job: Job) {
        match job {
            Job::CopyItems(ids) => match &self.backend {
                Some(b) => {
                    let mut paths = Vec::new();
                    for id in &ids {
                        if let Ok(p) = b.original_path(id) {
                            paths.push(p);
                        }
                    }
                    if paths.is_empty() {
                        let _ = self.tx.send(Msg::CopyReady {
                            paths,
                            image_bytes: None,
                            error: Some(crate::i18n::t("找不到可复制的原图文件").into()),
                        });
                    } else {
                        #[cfg(target_family = "wasm")]
                        {
                            // 网页演示：把演示素材 URL 抓成字节，复制真位图而不是伪路径文本。
                            if paths.len() == 1 {
                                if let Some(url) = crate::web_demo::asset_url(&paths[0]) {
                                    let ext = paths[0]
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .unwrap_or("png")
                                        .to_lowercase();
                                    let tx = self.tx.clone();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let msg = match crate::web_demo::fetch_bytes(&url).await {
                                            Ok(bytes) => Msg::CopyReady {
                                                paths: Vec::new(),
                                                image_bytes: Some((bytes, ext)),
                                                error: None,
                                            },
                                            Err(e) => Msg::CopyReady {
                                                paths: Vec::new(),
                                                image_bytes: None,
                                                error: Some(crate::i18n::tf("复制图片失败：{e}", &[("e", format!("{}", e))])),
                                            },
                                        };
                                        let _ = tx.send(msg);
                                    });
                                    return;
                                }
                            }
                            let _ = self.tx.send(Msg::Notice(
                                crate::i18n::t("网页演示版只支持单张图片复制").into(),
                            ));
                            return;
                        }
                        #[cfg(target_family = "wasm")]
                        let image_bytes: Option<(Vec<u8>, String)> = None;
                        #[cfg(not(target_family = "wasm"))]
                        let image_bytes = if paths.len() == 1 {
                            let is_img = b
                                .item(&ids[0])
                                .map(|it| it.kind == ItemKind::Image)
                                .unwrap_or(false);
                            if is_img {
                                let p = &paths[0];
                                let ext = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("png")
                                    .to_lowercase();
                                // SVG 等 GPUI 剪贴板解不了的格式只复制文件路径。
                                let clipboard_image = matches!(
                                    ext.as_str(),
                                    "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif"
                                        | "tiff" | "ico"
                                );
                                clipboard_image.then(|| std::fs::read(p).ok()).flatten().map(|bytes| (bytes, ext))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let _ = self.tx.send(Msg::CopyReady {
                            paths,
                            image_bytes,
                            error: None,
                        });
                    }
                }
                None => {
                    let _ = self.tx.send(Msg::CopyReady {
                        paths: Vec::new(),
                        image_bytes: None,
                        error: Some(crate::i18n::t("尚未打开图库").into()),
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::RevealInFinder(id) => match &self.backend {
                Some(b) => match b.original_path(&id) {
                    Ok(path) => {
                        if let Err(e) = crate::platform::shell::reveal_in_file_manager(&path) {
                            let _ = self.tx.send(Msg::Notice(crate::i18n::tf("无法定位文件：{e}", &[("e", format!("{}", e))])));
                        }
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Notice(err(e)));
                    }
                },
                None => {}
            },
            #[cfg(not(target_family = "wasm"))]
            Job::OpenExternal(id) => match &self.backend {
                Some(b) => match b.original_path(&id) {
                    Ok(path) => {
                        if let Err(e) = crate::platform::shell::open_path(&path) {
                            let _ = self.tx.send(Msg::Notice(crate::i18n::tf("无法外部打开：{e}", &[("e", format!("{}", e))])));
                        }
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Notice(err(e)));
                    }
                },
                None => {}
            },
            #[cfg(not(target_family = "wasm"))]
            Job::OpenVideo(id) => {
                if let Some(path) = self.backend.as_ref().and_then(|b| b.video_state(&id).ok()).and_then(|v| v.file) {
                    if let Err(error) = crate::platform::shell::open_path(&path) {
                        let _ = self.tx.send(Msg::Notice(crate::i18n::tf("无法打开视频：{error}", &[("error", format!("{}", error))])));
                    }
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::Export { ids, dest_dir } => match &self.backend {
                Some(b) => {
                    let mut ok = 0usize;
                    let mut fail = 0usize;
                    for id in &ids {
                        let item_res = b.item(id);
                        let path_res = b.original_path(id);
                        match (item_res, path_res) {
                            (Ok(item), Ok(src)) => {
                                let name = if item.original_filename.trim().is_empty() {
                                    format!("{}.{}", item.title, item.ext)
                                } else {
                                    item.original_filename.clone()
                                };
                                let dst = unique_dest(&dest_dir, &name);
                                if std::fs::copy(&src, &dst).is_ok() {
                                    ok += 1;
                                } else {
                                    fail += 1;
                                }
                            }
                            _ => fail += 1,
                        }
                    }
                    let msg = if fail == 0 {
                        crate::i18n::tf("已导出 {ok} 张原图到 {}", &[("ok", format!("{}", ok)), ("0", format!("{}", dest_dir.display()))])
                    } else {
                        crate::i18n::tf("导出完成：成功 {ok}，失败 {fail}", &[("ok", format!("{}", ok)), ("fail", format!("{}", fail))])
                    };
                    let _ = self.tx.send(Msg::Notice(msg));
                }
                None => {
                    let _ = self.tx.send(Msg::Notice(crate::i18n::t("尚未打开图库").into()));
                }
            },
            Job::ArticleMeta(id) => {
                let result = match &self.backend {
                    Some(b) => match b.item(&id) {
                        Ok(item) => {
                            // original_path 对文章返回封面或正文，向上找 item.json 得条目目录。
                            #[cfg(not(target_family = "wasm"))]
                            let dir = b.original_path(&id).ok().and_then(|p| {
                                let mut cur = p.parent();
                                while let Some(d) = cur {
                                    if d.join("item.json").is_file() {
                                        return Some(d.to_path_buf());
                                    }
                                    cur = d.parent();
                                }
                                None
                            });
                            // 网页演示库没有磁盘目录：正文直接随 ArticleDoc.text 送达。
                            #[cfg(target_family = "wasm")]
                            let dir: Option<PathBuf> = None;
                            Ok((item, dir))
                        }
                        Err(e) => Err(err(e)),
                    },
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::ArticleMeta { id, result });
            }
            Job::ArticleDoc(id) => {
                let markdown = match &self.backend {
                    // 统一走核心公开脱敏 Markdown（桌面读旧记录时不再直读 content.md 原文件）。
                    Some(b) => b.article_markdown(&id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::ArticleDoc { id, markdown });
            }
            Job::ArticleFull(id) => {
                match &self.backend {
                    Some(b) => match b.item(&id) {
                        Ok(item) => {
                            #[cfg(not(target_family = "wasm"))]
                            let video = (item.kind == ItemKind::Video || item.kind == ItemKind::Article)
                                .then(|| b.video_state(&id).ok())
                                .flatten()
                                .map(|state| ReaderVideoState {
                                    ready: state.ready,
                                    file: state.file,
                                });
                            // 网页演示没有本地视频文件。
                            #[cfg(target_family = "wasm")]
                            let video: Option<ReaderVideoState> = None;
                            #[cfg(not(target_family = "wasm"))]
                            let dir = b.original_path(&id).ok().and_then(|p| {
                                let mut cur = p.parent();
                                while let Some(d) = cur {
                                    if d.join("item.json").is_file() {
                                        return Some(d.to_path_buf());
                                    }
                                    cur = d.parent();
                                }
                                None
                            });
                            #[cfg(target_family = "wasm")]
                            let dir: Option<PathBuf> = None;
                            let (markdown, snapshot, quarantine) = if item.kind == ItemKind::Article {
                                match b.article(&id) {
                                    Ok(doc) if doc.quarantine.is_some() => (None, None, doc.quarantine),
                                    #[cfg(not(target_family = "wasm"))]
                                    Ok(doc) => {
                                        let md = b.article_markdown(&id).map_err(err);
                                        let snap = doc.html_path.filter(|path| path.is_file());
                                        (Some(md), snap, None)
                                    }
                                    #[cfg(target_family = "wasm")]
                                    Ok(doc) => (Some(Ok(doc.text)), doc.html_path, None),
                                    Err(e) => (Some(Err(err(e))), None, None),
                                }
                            } else {
                                (None, None, None)
                            };
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Ok(item),
                                dir,
                                markdown,
                                snapshot,
                                quarantine,
                                video,
                            });
                        }
                        Err(e) => {
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Err(err(e)),
                                dir: None,
                                markdown: None,
                                snapshot: None,
                                quarantine: None,
                                video: None,
                            });
                        }
                    },
                    None => {
                        let _ = self.tx.send(Msg::ArticleFull {
                            id,
                            item: Err(crate::i18n::t("尚未打开图库").into()),
                            dir: None,
                            markdown: None,
                            snapshot: None,
                            quarantine: None,
                            video: None,
                        });
                    }
                }
            }
            Job::OpenUrl(url) => super::open_url_with_notice(&self.tx, &url),
            Job::OpenItemSource(id) => {
                let url = self
                    .backend
                    .as_ref()
                    .and_then(|b| b.item(&id).ok())
                    .and_then(|item| item.open_source_url().map(str::to_string));
                match url {
                    Some(url) => super::open_url_with_notice(&self.tx, &url),
                    None => { let _ = self.tx.send(Msg::Notice(crate::i18n::t("该条目没有原网页链接").into())); }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::OpenPath(path) => match crate::snapshot_webview::sanitized_snapshot_open_path(&path) {
                Ok(open_path) => {
                    if let Err(e) = crate::platform::shell::open_path(&open_path) {
                        let _ = self.tx.send(Msg::Notice(crate::i18n::tf("无法打开文件：{e}", &[("e", format!("{}", e))])));
                    }
                }
                Err(e) => {
                    let _ = self.tx.send(Msg::Notice(crate::i18n::tf("无法打开文件：{e}", &[("e", e)])));
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::RevealPath { path } => {
                let _ = crate::platform::shell::reveal_in_file_manager(&path);
            }
            #[cfg(not(target_family = "wasm"))]
            Job::CopyQuietImage { path } => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png")
                    .to_lowercase();
                let clipboard_image = matches!(
                    ext.as_str(),
                    "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico"
                );
                let bytes = clipboard_image.then(|| std::fs::read(&path).ok()).flatten();
                let _ = self.tx.send(Msg::CopyReady {
                    paths: vec![path],
                    image_bytes: bytes.map(|b| (b, ext)),
                    error: None,
                });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietLoadLibraries => {
                let result = match quiet_cli::find_quiet_bin() {
                    Some(bin) => quiet_cli::list_libraries(&bin).map(|libs| (bin, libs)),
                    None => Err(crate::i18n::t("未找到 Quiet 连接组件（可在 Quiet 设置 → 连接 Agent 中安装）").into()),
                };
                let _ = self.tx.send(Msg::QuietLibraries(result));
            }
            #[cfg(not(target_family = "wasm"))]
            job @ (Job::ObsidianLoadVaults | Job::ExternalPresetDiscover(_)) => {
                self.run_external_registry_ops(job)
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietGalleryScan {
                repo_id,
                generation,
                root,
                cache,
                kind,
                force_reload,
                cancel,
            } => {
                if kind == fullfold_core::config::settings::ExternalRepoKind::Eagle {
                    return self.run_eagle_gallery_scan(
                        repo_id, generation, root, force_reload, cancel,
                    );
                }
                let started = std::time::Instant::now();
                let mut last_report = started - std::time::Duration::from_secs(1);
                let mut report = |progress: &fullfold_core::quiet_gallery::ScanProgress| {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return false;
                    }
                    if last_report.elapsed() >= std::time::Duration::from_millis(150) {
                        last_report = std::time::Instant::now();
                        let _ = self.tx.send(Msg::QuietGalleryProgress {
                            repo_id: repo_id.clone(),
                            generation,
                            progress: *progress,
                        });
                    }
                    true
                };
                let mut skipped_links = 0usize;
                let outcome = match kind {
                    fullfold_core::config::settings::ExternalRepoKind::Quiet => {
                        fullfold_core::quiet_gallery::scan_with_progress(
                            &root,
                            Some(&cache),
                            &mut report,
                        )
                        .map(|scan| (scan.gallery, scan.stats.cache_loaded))
                    }
                    fullfold_core::config::settings::ExternalRepoKind::Obsidian
                    | fullfold_core::config::settings::ExternalRepoKind::Folder => {
                        fullfold_core::external_source::scan_images_with_progress(
                            &root,
                            &mut report,
                        )
                        .map(|mut gallery| {
                            super::apple_ops::enrich_folder_video_metadata(&mut gallery, &root);
                            (gallery, false)
                        })
                    }
                    fullfold_core::config::settings::ExternalRepoKind::Logseq
                    | fullfold_core::config::settings::ExternalRepoKind::SiYuan
                    | fullfold_core::config::settings::ExternalRepoKind::Screenshots
                    | fullfold_core::config::settings::ExternalRepoKind::Telegram => {
                        let preset = fullfold_core::external_presets::FolderPreset::from_repo_kind(kind)
                            .unwrap_or(fullfold_core::external_presets::FolderPreset::Any);
                        fullfold_core::external_presets::scan_preset_dir(preset, &root, &mut report)
                            .map(|(mut gallery, stats)| {
                                skipped_links = stats.skipped_link_total();
                                super::apple_ops::enrich_folder_video_metadata(&mut gallery, &root);
                                let _ = fullfold_core::quiet_gallery::write_cached_gallery(
                                    &cache, &root, &gallery,
                                );
                                (gallery, false)
                            })
                    }
                    fullfold_core::config::settings::ExternalRepoKind::ApplePhotos => {
                        // Apple 照片扫描统一在独立 ApplePool 工作线程执行，主 bg 循环已分流。
                        Err(fullfold_core::CoreError::Unsupported(
                            "iCloud 照片扫描应由独立工作线程执行".to_string(),
                        ))
                    }
                    fullfold_core::config::settings::ExternalRepoKind::Eagle => {
                        unreachable!("Eagle 扫描已在上方分流到内存目录缓存")
                    }
                };
                match outcome {
                    Ok((gallery, cache_used)) => {
                        let result = Ok(QuietGalleryOutcome {
                            root,
                            gallery,
                            scan_ms: started.elapsed().as_millis() as u64,
                            cache_used,
                            eagle_folders: None,
                            skipped_links,
                        });
                        let _ = self.tx.send(Msg::QuietGalleryScanned {
                            repo_id,
                            generation,
                            result,
                        });
                    }
                    Err(fullfold_core::CoreError::Canceled) => {
                        let _ = self.tx.send(Msg::QuietGalleryCanceled { repo_id, generation });
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::QuietGalleryScanned {
                            repo_id,
                            generation,
                            result: Err(e.to_string()),
                        });
                    }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::ExternalRepoCountScan {
                repo_id,
                apple_stamp,
                root,
                cache,
                kind,
            } => {
                let result = external_count::scan_repo_count(&root, &cache, kind);
                let _ = self
                    .tx
                    .send(Msg::ExternalRepoCountScanned { repo_id, apple_stamp, result });
            }
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietThumb { .. } => self.run_quiet_thumb(job),
            #[cfg(not(target_family = "wasm"))]
            Job::QuietLoadFolders {
                bin,
                library,
                library_key,
                cli_library,
            } => {
                let result = quiet_cli::list_folders_in(&bin, &library, cli_library.as_deref());
                let _ = self.tx.send(Msg::QuietFolders {
                    library_key,
                    result,
                });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietCreateFolder {
                bin,
                library,
                library_key,
                cli_library,
                parent_in,
                name,
            } => {
                let result = quiet_cli::create_folder_in(
                    &bin,
                    cli_library.as_deref(),
                    &parent_in,
                    &name,
                )
                .map(|created| {
                    if cli_library.is_some() && !library.is_empty() {
                        let prefix = format!("{library}/");
                        if created.starts_with(&prefix) {
                            created
                        } else {
                            format!("{prefix}{}", created.trim_start_matches('/'))
                        }
                    } else {
                        created
                    }
                });
                let _ = self.tx.send(Msg::QuietFolderCreated {
                    library,
                    library_key,
                    cli_library,
                    result,
                });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietCliImport {
                bin,
                ids,
                target_in,
                title_override,
                include_highlights,
                open_after,
                library_root,
                cli_library,
                relink,
                target_lang,
            } => {
                match &self.backend {
                    Some(b) => {
                        let backend = b.clone();
                        let tx = self.tx.clone();
                        // 批量导出要与列表/搜索/切目录并行，不能占着后台查询队列。
                        let _ = thread::Builder::new()
                            .name("fullfold-quiet-import".into())
                            .spawn(move || {
                                let progress_tx = tx.clone();
                                let mut progress =
                                    |done: usize, total: usize, title: &str| {
                                        let _ = progress_tx.send(Msg::QuietImportProgress {
                                            done,
                                            total,
                                            title: title.to_string(),
                                        });
                                    };
                                let result = quiet_import(
                                    &backend,
                                    &bin,
                                    &ids,
                                    &target_in,
                                    title_override.as_deref(),
                                    include_highlights,
                                    open_after,
                                    library_root.as_deref(),
                                    cli_library.as_deref(),
                                    relink,
                                    target_lang.as_deref(),
                                    &mut progress,
                                );
                                let _ = tx.send(Msg::QuietCliDone(result));
                            });
                    }
                    None => {
                        let _ = self.tx.send(Msg::QuietCliDone(Err(crate::i18n::t("尚未打开图库").into())));
                    }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietSyncScan { sync_gen } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-quiet-scan".into())
                        .spawn(move || quiet_sync_scan(&backend, &tx, sync_gen));
                }
                None => {
                    let _ = self.tx.send(Msg::QuietScanDone {
                        sync_gen,
                        manual: false,
                        error: Some(crate::i18n::t("尚未打开图库").into()),
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::QuietSyncDoc {
                id,
                manual,
                sync_gen,
            } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-quiet-sync-doc".into())
                        .spawn(move || {
                            quiet_sync::quiet_sync_doc(&backend, &tx, &id, manual, sync_gen)
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::QuietScanDone {
                        sync_gen,
                        manual,
                        error: Some(crate::i18n::t("尚未打开图库").into()),
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::QuietApplyRemote { id } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-quiet-apply".into())
                        .spawn(move || {
                            let result = quiet_sync::quiet_apply_remote(&backend, &id)
                                .map_err(|e| e.to_string());
                            let _ = tx.send(Msg::QuietRemoteApplied { id, result });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::QuietRemoteApplied {
                        id,
                        result: Err(crate::i18n::t("尚未打开图库").into()),
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::QuietPushNotes { id, enqueue } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-quiet-push".into())
                        .spawn(move || {
                            let (item, pushed, pending, error) =
                                quiet_push_notes(&backend, &id, enqueue);
                            let _ = tx.send(Msg::QuietNotesPushed {
                                id,
                                pushed,
                                pending,
                                error,
                                item,
                            });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::QuietNotesPushed {
                        id,
                        pushed: 0,
                        pending: 0,
                        error: Some(crate::i18n::t("尚未打开图库").into()),
                        item: None,
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::QuietOpenDoc {
                bin,
                library,
                doc,
                fallback_path,
            } => {
                if let Err(e) = quiet_cli::open_doc(&bin, &doc, library.as_deref()) {
                    // 唤起失败也要有反应：定位到文档文件，并给出说人话的提示。
                    let message = match fallback_path {
                        Some(path) => {
                            let _ = crate::platform::shell::reveal_in_file_manager(&path);
                            crate::i18n::tf("无法在 Quiet 中打开（{e}），已在文件夹中定位文档", &[("e", format!("{}", e))])
                        }
                        None => crate::i18n::tf("无法在 Quiet 中打开：{e}", &[("e", format!("{}", e))]),
                    };
                    let _ = self.tx.send(Msg::Notice(message));
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietUnlink { id } => {
                let result = match &self.backend {
                    Some(b) => b.quiet_unlink(&id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::QuietUnlinked { id, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietVersions(id) => {
                let result = match &self.backend {
                    Some(b) => b.quiet_versions(&id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::QuietVersions { id, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietVersionRestore { id, file } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-quiet-restore".into())
                        .spawn(move || {
                            let result = quiet_sync::quiet_restore_version(&backend, &id, &file);
                            let _ = tx.send(Msg::QuietVersionRestored { id, result });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::QuietVersionRestored {
                        id,
                        result: Err(crate::i18n::t("尚未打开图库").to_string()),
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::QuietSearchDocs {
                bin,
                library,
                query,
            } => {
                // 文档可能已被移到别的库：先按原库搜，搜不到再全局搜一次。
                let mut result = quiet_cli::search_docs(&bin, library.as_deref(), &query);
                if library.is_some()
                    && result
                        .as_ref()
                        .map(|hits| hits.is_empty())
                        .unwrap_or(true)
                {
                    result = quiet_cli::search_docs(&bin, None, &query);
                }
                let _ = self.tx.send(Msg::QuietDocsFound { result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietLinkDoc { id, doc } => {
                // 重连要把真实库根记回条目；检测到多个同名库时优先按保存路径精确匹配，
                // 缺失路径且存在冲突时明确报错引导选择，绝不盲取第一个库错绑。
                let mut doc = doc;
                doc.path = doc.path.replace('\\', "/");
                let mut resolve_error: Option<String> = None;
                if doc.library_path.is_empty() {
                    let saved_root = self
                        .backend
                        .as_ref()
                        .and_then(|b| b.item(&id).ok())
                        .and_then(|item| item.quiet_doc)
                        .filter(|prev| prev.library == doc.library && !prev.library_path.is_empty())
                        .map(|prev| prev.library_path);
                    if let Some(bin) = quiet_cli::find_quiet_bin() {
                        match quiet_cli::list_libraries(&bin) {
                            Ok(libraries) => {
                                match quiet_sync::resolve_relink_library_root(
                                    &libraries,
                                    &doc.library,
                                    saved_root.as_deref(),
                                ) {
                                    Ok(Some(root)) => doc.library_path = root,
                                    Ok(None) => {}
                                    Err(candidates) => {
                                        let paths: Vec<&str> =
                                            candidates.iter().map(|c| c.path.as_str()).collect();
                                        resolve_error = Some(crate::i18n::tf("检测到多个名为「{}」的 Quiet 仓库，请先选择对应的目标仓库（{}）", &[("0", format!("{}", doc.library)), ("1", format!("{}", paths.join(" / ")))]));
                                    }
                                }
                            }
                            Err(e) => {
                                crate::logging::line(
                                    "WARN",
                                    &format!("quiet relink list_libraries failed: {e}"),
                                );
                            }
                        }
                    } else if let Some(root) = saved_root {
                        doc.library_path = root;
                    }
                }
                let result = if let Some(err_msg) = resolve_error {
                    Err(err_msg)
                } else {
                    match &self.backend {
                        Some(b) => b.quiet_link(&id, doc).map_err(err),
                        None => Err(crate::i18n::t("尚未打开图库").into()),
                    }
                };
                let _ = self.tx.send(Msg::QuietDocLinked { id, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietVersionRead { id, file } => {
                let result = match &self.backend {
                    Some(b) => b.quiet_version_read(&id, &file).map_err(err),
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::QuietVersionContent { id, file, result });
            }
            #[cfg(not(target_family = "wasm"))]
            job @ (Job::PdfExport { .. }
            | Job::ObsidianExport { .. }
            | Job::ObsidianLoadFolders { .. }
            | Job::ObsidianCreateFolder { .. }) => {
                if matches!(job, Job::PdfExport { .. }) { super::pdf_export::run_job(self.backend.as_ref(), &self.tx, job); }
                else { super::obsidian_export::run_job(self.backend.as_ref(), &self.tx, job); }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietExport { id, dest, target_lang } => {
                super::quiet_export_ops::run(&self.tx, self.backend.as_ref(), id, dest, target_lang.as_deref());
            }
            _ => unreachable!("job dispatched to wrong worker"),
        }
    }
}
