//! Apple / iCloud 照片与本地视频封面相关的后台任务实现（从 desktop_ops 拆出，守住单文件体量红线）。

#![cfg(not(target_family = "wasm"))]

use super::*;

/// QuietThumb 任务入口：Apple 合成源走 PhotoKit 本地缩略图，本地视频走 AVFoundation 封面，
/// 其余普通文件仍走核心库既有缩略图缓存。
pub(super) fn quiet_thumb_result(
    backend: Option<&SharedBackend>,
    source: &std::path::Path,
    px: u32,
    cache_root: &std::path::Path,
) -> std::result::Result<PathBuf, String> {
    if let Some(local_id) = crate::platform::apple_photos::source_local_id(source) {
        let hash = crate::platform::apple_photos::id_hash_hex(&local_id);
        let dest = cache_root
            .join("apple-photos")
            .join("thumbs")
            .join(format!("{hash}-{px}.jpg"));
        if dest.is_file() {
            return Ok(dest);
        }
        use crate::platform::apple_photos::ThumbOutcome;
        return match crate::platform::apple_photos::thumbnail_jpeg(&local_id, px) {
            ThumbOutcome::Ready(bytes) => write_cache_file(&dest, &bytes).map(|_| dest),
            ThumbOutcome::CloudOnly => {
                Err(crate::platform::apple_photos::CLOUD_ONLY_ERROR.to_string())
            }
            ThumbOutcome::Failed(message) => Err(message),
        };
    }
    if source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| fullfold_core::quiet_gallery::is_video_ext(&e.to_ascii_lowercase()))
        .unwrap_or(false)
    {
        let hash = crate::platform::apple_photos::id_hash_hex(&source.to_string_lossy());
        let mtime = source
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let dest = cache_root
            .join("video-thumbs")
            .join(format!("{hash}-{mtime}-{px}.jpg"));
        if dest.is_file() {
            return Ok(dest);
        }
        return match crate::platform::media_probe::video_poster_jpeg(source, px) {
            Some(bytes) => write_cache_file(&dest, &bytes).map(|_| dest),
            None => Err(crate::i18n::t("视频封面生成失败").into()),
        };
    }
    match backend {
        Some(b) => b.quiet_thumbnail(source, px).map_err(err),
        None => Err(crate::i18n::t("尚未打开图库").into()),
    }
}

/// 分发 Apple 照片相关后台任务。
pub(super) fn run_job(tx: &MsgSink, backend: Option<&SharedBackend>, job: Job) {
    match job {
        Job::ApplePhotosStatus => {
            let status = crate::platform::apple_photos::authorization_status();
            let _ = tx.send(Msg::ApplePhotosStatus(status));
        }
        Job::ApplePhotosRequestPermission => {
            let status = if !crate::platform::apple_photos::supported() {
                fullfold_core::apple_photos::PhotoPermission::NotDetermined
            } else {
                let (done_tx, done_rx) = std::sync::mpsc::channel();
                crate::platform::apple_photos::request_authorization(move |status| {
                    let _ = done_tx.send(status);
                });
                done_rx
                    .recv_timeout(std::time::Duration::from_secs(300))
                    .unwrap_or_else(|_| crate::platform::apple_photos::authorization_status())
            };
            let _ = tx.send(Msg::ApplePhotosStatus(status));
        }
        Job::ApplePhotosPreview {
            local_id,
            width,
            height,
            dest,
        } => {
            use crate::platform::apple_photos::ThumbOutcome;
            let result =
                match crate::platform::apple_photos::preview_jpeg(&local_id, width, height) {
                    ThumbOutcome::Ready(bytes) => match write_cache_file(&dest, &bytes) {
                        Ok(()) => AppleFetchOutcome::Ready(dest),
                        Err(message) => AppleFetchOutcome::Failed(message),
                    },
                    ThumbOutcome::CloudOnly => AppleFetchOutcome::CloudOnly,
                    ThumbOutcome::Failed(message) => AppleFetchOutcome::Failed(message),
                };
            let _ = tx.send(Msg::ApplePhotosPreview { local_id, result });
        }
        Job::ApplePhotosVideoPrepare {
            local_id,
            filename: _,
            dest,
        } => {
            use crate::platform::apple_photos::ThumbOutcome;
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let result = match crate::platform::apple_photos::export_original(&local_id, &dest) {
                ThumbOutcome::Ready(_) if dest.is_file() => AppleFetchOutcome::Ready(dest),
                ThumbOutcome::Ready(_) => {
                    AppleFetchOutcome::Failed(crate::i18n::t("视频原件写入失败").to_string())
                }
                ThumbOutcome::CloudOnly => {
                    let _ = std::fs::remove_file(&dest);
                    AppleFetchOutcome::CloudOnly
                }
                ThumbOutcome::Failed(message) => {
                    let _ = std::fs::remove_file(&dest);
                    AppleFetchOutcome::Failed(message)
                }
            };
            let _ = tx.send(Msg::ApplePhotosVideoPrepared { local_id, result });
        }
        Job::ApplePhotosImport {
            items,
            folder,
            cancel,
        } => run_apple_import(tx, backend, items, folder, cancel),
        _ => unreachable!("job dispatched to wrong apple worker"),
    }
}

fn run_apple_import(
    tx: &MsgSink,
    backend: Option<&SharedBackend>,
    items: Vec<AppleImportItem>,
    folder: Option<FolderId>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) {
    let Some(backend) = backend else {
        let _ = tx.send(Msg::ImportDone(Err(crate::i18n::t("尚未打开图库").into())));
        return;
    };
    let total = items.len();
    let mut report = ImportReport::default();
    let mut failed_count = 0usize;
    for (index, item) in items.into_iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let _ = tx.send(Msg::ImportProgress(ImportProgress {
            done: index,
            total,
            current: item.filename.clone(),
            duplicates: report.duplicates,
            failed: failed_count,
        }));
        let source = if item.is_video {
            let ext = item
                .filename
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .filter(|ext| fullfold_core::quiet_gallery::is_video_ext(ext))
                .unwrap_or_else(|| "mov".to_string());
            let stamp = format!(
                "fullfold-apple-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(index as u128)
            );
            let tmp_dir = std::env::temp_dir().join(stamp);
            let _ = std::fs::create_dir_all(&tmp_dir);
            let video_tmp = tmp_dir.join(format!("source.{ext}"));
            use crate::platform::apple_photos::ThumbOutcome;
            match crate::platform::apple_photos::export_original(&item.local_id, &video_tmp) {
                ThumbOutcome::Ready(_) if video_tmp.is_file() => {
                    let meta = crate::platform::media_probe::probe_video(&video_tmp);
                    let poster_tmp = tmp_dir.join("poster.jpg");
                    let poster = crate::platform::media_probe::video_poster_jpeg(&video_tmp, 512)
                        .and_then(|bytes| {
                            std::fs::write(&poster_tmp, bytes)
                                .ok()
                                .map(|_| poster_tmp.clone())
                        });
                    Some((
                        ImportSource::LocalVideo {
                            path: video_tmp.clone(),
                            filename: item.filename.clone(),
                            poster,
                            duration_ms: if item.duration_ms > 0 {
                                item.duration_ms
                            } else {
                                meta.map(|m| m.duration_ms).unwrap_or(0)
                            },
                            width: if item.width > 0 {
                                item.width
                            } else {
                                meta.map(|m| m.width).unwrap_or(0)
                            },
                            height: if item.height > 0 {
                                item.height
                            } else {
                                meta.map(|m| m.height).unwrap_or(0)
                            },
                        },
                        tmp_dir.clone(),
                    ))
                }
                ThumbOutcome::CloudOnly => {
                    failed_count += 1;
                    report.failed.push((
                        item.filename.clone(),
                        crate::i18n::t("原件在 iCloud 云端，联网后重试").to_string(),
                    ));
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    None
                }
                ThumbOutcome::Failed(message) => {
                    failed_count += 1;
                    report.failed.push((item.filename.clone(), message));
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    None
                }
                ThumbOutcome::Ready(_) => {
                    failed_count += 1;
                    report.failed.push((
                        item.filename.clone(),
                        crate::i18n::t("视频原件写入失败").to_string(),
                    ));
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    None
                }
            }
        } else {
            use crate::platform::apple_photos::ThumbOutcome;
            match crate::platform::apple_photos::preview_jpeg(
                &item.local_id,
                item.width.max(1920),
                item.height.max(1920),
            ) {
                ThumbOutcome::Ready(bytes) => Some((
                    ImportSource::Bytes {
                        bytes,
                        filename: item.filename.clone(),
                    },
                    std::env::temp_dir().join("fullfold-apple-noop"),
                )),
                ThumbOutcome::CloudOnly => {
                    failed_count += 1;
                    report.failed.push((
                        item.filename.clone(),
                        crate::i18n::t("原件在 iCloud 云端，联网后重试").to_string(),
                    ));
                    None
                }
                ThumbOutcome::Failed(message) => {
                    failed_count += 1;
                    report.failed.push((item.filename.clone(), message));
                    None
                }
            }
        };
        let Some((source, tmp_dir)) = source else {
            continue;
        };
        let outcome = backend.import_cancelable(vec![source], &cancel, &mut |_| {});
        if tmp_dir != std::env::temp_dir().join("fullfold-apple-noop") {
            let _ = std::fs::remove_dir_all(&tmp_dir);
        }
        match outcome {
            Ok(single) => {
                report.imported += single.imported;
                report.imported_ids.extend(single.imported_ids);
                report.duplicates += single.duplicates;
                report.failed.extend(single.failed);
            }
            Err(e) => {
                failed_count += 1;
                report.failed.push((item.filename.clone(), e.to_string()));
            }
        }
    }
    if let Some(fid) = folder {
        if !report.imported_ids.is_empty() {
            let patch = Patch {
                add_folders: vec![fid],
                ..Default::default()
            };
            let _ = backend.patch_many(&report.imported_ids, &patch);
        }
    }
    let _ = tx.send(Msg::ImportDone(Ok(report)));
}

/// 写入缓存文件（先写同目录临时文件再改名，避免半截文件被 UI 读取）。
pub(super) fn write_cache_file(
    dest: &std::path::Path,
    bytes: &[u8],
) -> std::result::Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建缓存目录失败：{e}"))?;
    }
    let tmp = dest.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入缓存失败：{e}"))?;
    std::fs::rename(&tmp, dest).map_err(|e| format!("替换缓存失败：{e}"))?;
    Ok(())
}

/// 外部文件夹 / Obsidian 扫描出的视频补齐时长、宽高（探测失败保持 0，UI 自动降级）。
pub(super) fn enrich_folder_video_metadata(
    gallery: &mut fullfold_core::quiet_gallery::QuietGallery,
    root: &std::path::Path,
) {
    for image in gallery
        .uncategorized
        .iter_mut()
        .chain(gallery.groups.iter_mut().flat_map(|group| group.images.iter_mut()))
    {
        if !image.is_video {
            continue;
        }
        let mut abs = root.to_path_buf();
        for part in image.rel.split('/') {
            if !part.is_empty() && part != "." {
                abs.push(part);
            }
        }
        if let Some(meta) = crate::platform::media_probe::probe_video(&abs) {
            if image.width == 0 {
                image.width = meta.width;
            }
            if image.height == 0 {
                image.height = meta.height;
            }
            if image.duration_ms == 0 {
                image.duration_ms = meta.duration_ms;
            }
        }
    }
}
