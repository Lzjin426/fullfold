//! Apple / iCloud 照片与本地视频封面相关的后台任务实现（在独立有界工作池中执行）。

#![cfg(not(target_family = "wasm"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "fullfold-apple-{tag}-{}-{stamp}-{seq}",
        std::process::id()
    ))
}

fn canceled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// QuietThumb 任务入口：Apple 合成源走 PhotoKit 本地缩略图，本地视频走 AVFoundation 封面，
/// 其余普通文件仍走核心库既有缩略图缓存。
pub(super) fn quiet_thumb_result(
    backend: Option<&SharedBackend>,
    source: &Path,
    px: u32,
    cache_root: &Path,
    cancel: Option<Arc<AtomicBool>>,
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
        return match crate::platform::apple_photos::thumbnail_jpeg(&local_id, px, cancel) {
            ThumbOutcome::Ready(bytes) => write_cache_file(&dest, &bytes).map(|_| dest),
            ThumbOutcome::CloudOnly => {
                Err(crate::platform::apple_photos::CLOUD_ONLY_ERROR.to_string())
            }
            ThumbOutcome::Canceled => {
                Err(crate::platform::apple_photos::CANCELED_ERROR.to_string())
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
        if canceled(cancel.as_deref()) {
            return Err(crate::platform::apple_photos::CANCELED_ERROR.to_string());
        }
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
            Some(bytes) => {
                if canceled(cancel.as_deref()) {
                    Err(crate::platform::apple_photos::CANCELED_ERROR.to_string())
                } else {
                    write_cache_file(&dest, &bytes).map(|_| dest)
                }
            }
            None => Err(crate::i18n::t("视频封面生成失败").into()),
        };
    }
    match backend {
        Some(b) => b.quiet_thumbnail(source, px).map_err(err),
        None => Err(crate::i18n::t("尚未打开图库").into()),
    }
}

fn send_preview_result(
    tx: &MsgSink,
    local_id: String,
    generation: u64,
    outcome: crate::platform::apple_photos::ThumbOutcome,
    dest: PathBuf,
) {
    use crate::platform::apple_photos::ThumbOutcome;
    if matches!(outcome, ThumbOutcome::Canceled) {
        return;
    }
    let result = match outcome {
        ThumbOutcome::Ready(bytes) => match write_cache_file(&dest, &bytes) {
            Ok(()) => AppleFetchOutcome::Ready(dest),
            Err(message) => AppleFetchOutcome::Failed(message),
        },
        ThumbOutcome::CloudOnly => AppleFetchOutcome::CloudOnly,
        ThumbOutcome::Failed(message) => AppleFetchOutcome::Failed(message),
        ThumbOutcome::Canceled => return,
    };
    let _ = tx.send(Msg::ApplePhotosPreview {
        local_id,
        generation,
        result,
    });
}

fn send_video_result(
    tx: &MsgSink,
    local_id: String,
    generation: u64,
    result: AppleFetchOutcome,
) {
    let _ = tx.send(Msg::ApplePhotosVideoPrepared {
        local_id,
        generation,
        result,
    });
}

fn run_apple_scan(
    tx: &MsgSink,
    repo_id: String,
    generation: u64,
    root: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    if !crate::platform::apple_photos::supported()
        || !crate::platform::apple_photos::authorization_status().can_read()
    {
        let result = Ok(QuietGalleryOutcome {
            root,
            gallery: fullfold_core::quiet_gallery::QuietGallery::default(),
            scan_ms: 0,
            cache_used: false,
        });
        let _ = tx.send(Msg::QuietGalleryScanned {
            repo_id,
            generation,
            result,
        });
        return;
    }
    let started = std::time::Instant::now();
    let outcome = crate::platform::apple_photos::fetch_assets_cancellable(Some(cancel.as_ref()));
    if cancel.load(Ordering::Relaxed) {
        let _ = tx.send(Msg::QuietGalleryCanceled {
            repo_id,
            generation,
        });
        return;
    }
    match outcome {
        Ok(assets) => {
            let gallery = fullfold_core::apple_photos::gallery_from_assets(assets);
            let _ = tx.send(Msg::QuietGalleryScanned {
                repo_id,
                generation,
                result: Ok(QuietGalleryOutcome {
                    root,
                    gallery,
                    scan_ms: started.elapsed().as_millis() as u64,
                    cache_used: false,
                }),
            });
        }
        Err(message) if message == crate::platform::apple_photos::FETCH_CANCELED_ERROR => {
            let _ = tx.send(Msg::QuietGalleryCanceled {
                repo_id,
                generation,
            });
        }
        Err(message) => {
            let _ = tx.send(Msg::QuietGalleryScanned {
                repo_id,
                generation,
                result: Err(message),
            });
        }
    }
}

/// 分发 Apple 照片相关后台任务（由独立 `ApplePool` 工作线程调用）。
pub(super) fn run_job(tx: &MsgSink, backend: Option<&SharedBackend>, job: Job) {
    use crate::platform::apple_photos::ThumbOutcome;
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
            generation,
            cancel,
        } => {
            let outcome = crate::platform::apple_photos::preview_jpeg(
                &local_id,
                width,
                height,
                Some(cancel.clone()),
            );
            if !cancel.load(Ordering::Relaxed) {
                send_preview_result(tx, local_id, generation, outcome, dest);
            }
        }
        Job::ApplePhotosVideoPrepare {
            local_id,
            filename: _,
            dest,
            generation,
            cancel,
        } => {
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let outcome =
                crate::platform::apple_photos::export_original(&local_id, &dest, Some(cancel.clone()));
            if cancel.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(&dest);
                return;
            }
            let result = match outcome {
                ThumbOutcome::Ready(_) if dest.is_file() => {
                    fullfold_core::cache::trim_after_cache_write(&dest, Some(&dest));
                    if dest.is_file() {
                        AppleFetchOutcome::Ready(dest)
                    } else {
                        AppleFetchOutcome::Failed(crate::i18n::t("视频原件写入失败").to_string())
                    }
                }
                ThumbOutcome::Ready(_) => {
                    AppleFetchOutcome::Failed(crate::i18n::t("视频原件写入失败").to_string())
                }
                ThumbOutcome::CloudOnly => {
                    let _ = std::fs::remove_file(&dest);
                    AppleFetchOutcome::CloudOnly
                }
                ThumbOutcome::Canceled => {
                    let _ = std::fs::remove_file(&dest);
                    return;
                }
                ThumbOutcome::Failed(message) => {
                    let _ = std::fs::remove_file(&dest);
                    AppleFetchOutcome::Failed(message)
                }
            };
            send_video_result(tx, local_id, generation, result);
        }
        Job::ApplePhotosImport {
            items,
            folder,
            cancel,
        } => run_apple_import(tx, backend, items, folder, cancel),
        Job::QuietThumb {
            source,
            px,
            cache_root,
            generation,
            cancel,
        } => {
            let result = quiet_thumb_result(
                backend,
                &source,
                px,
                &cache_root,
                Some(cancel.clone()),
            );
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(Msg::QuietThumb {
                source,
                px,
                generation,
                path: result,
            });
        }
        Job::QuietGalleryScan {
            repo_id,
            generation,
            root,
            cache: _,
            kind,
            cancel,
        } => {
            debug_assert_eq!(
                kind,
                fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            );
            run_apple_scan(tx, repo_id, generation, root, cancel);
        }
        Job::ExternalRepoCountScan {
            repo_id,
            root: _,
            cache: _,
            kind,
        } => {
            debug_assert_eq!(
                kind,
                fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            );
            let result = Ok(crate::platform::apple_photos::asset_count_lightweight());
            let _ = tx.send(Msg::ExternalRepoCountScanned { repo_id, result });
        }
        _ => unreachable!("job dispatched to wrong apple worker"),
    }
}

#[derive(Debug)]
pub(crate) enum PrepFailure {
    CloudOnly,
    Canceled,
    Failed(String),
}

fn filename_ext(filename: &str) -> String {
    filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_direct_photo_ext(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico"
    )
}

fn outcome_failure(outcome: crate::platform::apple_photos::ThumbOutcome) -> PrepFailure {
    use crate::platform::apple_photos::ThumbOutcome;
    match outcome {
        ThumbOutcome::CloudOnly => PrepFailure::CloudOnly,
        ThumbOutcome::Canceled => PrepFailure::Canceled,
        ThumbOutcome::Failed(message) => PrepFailure::Failed(message),
        ThumbOutcome::Ready(_) => {
            PrepFailure::Failed(crate::i18n::t("照片数据为空").to_string())
        }
    }
}

/// 准备单张 Apple 照片导入源：原生支持格式优先导出真正原件；HEIC/HEIF/AVIF 等转码为
/// 最大分辨率 JPEG，并把文件名扩展名对齐到真实字节格式（如 `.HEIC` → `.jpg`）。
fn prepare_apple_photo_source(
    item: &AppleImportItem,
    cancel: Arc<AtomicBool>,
) -> std::result::Result<ImportSource, PrepFailure> {
    prepare_apple_photo_source_with(
        item,
        cancel,
        |local_id, dest, cancel| {
            crate::platform::apple_photos::export_original(local_id, dest, cancel)
        },
        |local_id, cancel| {
            crate::platform::apple_photos::transcode_photo_jpeg(local_id, cancel)
        },
    )
}

/// 与 `prepare_apple_photo_source` 相同，但可注入原件导出 / 转码实现（回归测试用）。
pub(crate) fn prepare_apple_photo_source_with<F, G>(
    item: &AppleImportItem,
    cancel: Arc<AtomicBool>,
    export: F,
    transcode: G,
) -> std::result::Result<ImportSource, PrepFailure>
where
    F: FnOnce(&str, &Path, Option<Arc<AtomicBool>>) -> crate::platform::apple_photos::ThumbOutcome,
    G: FnOnce(&str, Option<Arc<AtomicBool>>) -> crate::platform::apple_photos::ThumbOutcome,
{
    use crate::platform::apple_photos::ThumbOutcome;
    if canceled(Some(cancel.as_ref())) {
        return Err(PrepFailure::Canceled);
    }
    let ext = filename_ext(&item.filename);
    if is_direct_photo_ext(&ext) {
        let tmp_dir = unique_temp_dir("photo");
        // 先创建临时目录再导出原件，避免 PhotoKit 因父目录不存在直接失败。
        let _ = std::fs::create_dir_all(&tmp_dir);
        let tmp_file = tmp_dir.join(format!("original.{ext}"));
        let outcome = export(&item.local_id, &tmp_file, Some(cancel.clone()));
        match outcome {
            ThumbOutcome::Ready(_) if tmp_file.is_file() => {
                if canceled(Some(cancel.as_ref())) {
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    return Err(PrepFailure::Canceled);
                }
                let bytes = std::fs::read(&tmp_file).ok().filter(|bytes| !bytes.is_empty());
                let _ = std::fs::remove_dir_all(&tmp_dir);
                if let Some(bytes) = bytes {
                    if let Some(filename) =
                        crate::platform::apple_photos::align_import_filename_with_bytes(
                            &item.filename,
                            &bytes,
                        )
                    {
                        return Ok(ImportSource::Bytes { bytes, filename });
                    }
                }
                // 原件内容与扩展名不一致或 core 不支持：落回转码路径。
            }
            ThumbOutcome::Canceled => {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                return Err(PrepFailure::Canceled);
            }
            // 原件导出云端/本地失败或未落盘：一律安全回退到转码路径。
            ThumbOutcome::CloudOnly
            | ThumbOutcome::Failed(_)
            | ThumbOutcome::Ready(_) => {
                let _ = std::fs::remove_dir_all(&tmp_dir);
            }
        }
    }
    if canceled(Some(cancel.as_ref())) {
        return Err(PrepFailure::Canceled);
    }
    match transcode(&item.local_id, Some(cancel.clone())) {
        ThumbOutcome::Ready(bytes) => {
            if canceled(Some(cancel.as_ref())) {
                return Err(PrepFailure::Canceled);
            }
            let filename = crate::platform::apple_photos::align_import_filename_with_bytes(
                &item.filename,
                &bytes,
            )
            .ok_or_else(|| {
                PrepFailure::Failed(crate::i18n::t("照片转码结果无法识别").to_string())
            })?;
            Ok(ImportSource::Bytes { bytes, filename })
        }
        other => Err(outcome_failure(other)),
    }
}

/// 准备单条 Apple 视频导入源：按需导出原件到临时目录，返回 `(LocalVideo, 临时目录)`。
fn prepare_apple_video_source(
    item: &AppleImportItem,
    cancel: Arc<AtomicBool>,
) -> std::result::Result<(ImportSource, PathBuf), PrepFailure> {
    use crate::platform::apple_photos::ThumbOutcome;
    let ext = filename_ext(&item.filename);
    let ext = if fullfold_core::quiet_gallery::is_video_ext(&ext) {
        ext
    } else {
        "mov".to_string()
    };
    let tmp_dir = unique_temp_dir("video");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let video_tmp = tmp_dir.join(format!("source.{ext}"));
    match crate::platform::apple_photos::export_original(
        &item.local_id,
        &video_tmp,
        Some(cancel.clone()),
    ) {
        ThumbOutcome::Ready(_) if video_tmp.is_file() => {
            if canceled(Some(cancel.as_ref())) {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                return Err(PrepFailure::Canceled);
            }
            let meta = crate::platform::media_probe::probe_video(&video_tmp);
            let poster_tmp = tmp_dir.join("poster.jpg");
            let poster = crate::platform::media_probe::video_poster_jpeg(&video_tmp, 512).and_then(
                |bytes| {
                    std::fs::write(&poster_tmp, bytes)
                        .ok()
                        .map(|_| poster_tmp.clone())
                },
            );
            Ok((
                ImportSource::LocalVideo {
                    path: video_tmp,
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
                tmp_dir,
            ))
        }
        ThumbOutcome::CloudOnly => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Err(PrepFailure::CloudOnly)
        }
        ThumbOutcome::Canceled => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Err(PrepFailure::Canceled)
        }
        ThumbOutcome::Failed(message) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Err(PrepFailure::Failed(message))
        }
        ThumbOutcome::Ready(_) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Err(PrepFailure::Failed(
                crate::i18n::t("视频原件写入失败").to_string(),
            ))
        }
    }
}

fn run_apple_import(
    tx: &MsgSink,
    backend: Option<&SharedBackend>,
    items: Vec<AppleImportItem>,
    folder: Option<FolderId>,
    cancel: Arc<AtomicBool>,
) {
    let Some(backend) = backend else {
        let _ = tx.send(Msg::ImportDone(Err(crate::i18n::t("尚未打开图库").into())));
        return;
    };
    let total = items.len();
    let mut report = ImportReport::default();
    let mut failed_count = 0usize;
    for (index, item) in items.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let _ = tx.send(Msg::ImportProgress(ImportProgress {
            done: index,
            total,
            current: item.filename.clone(),
            duplicates: report.duplicates,
            failed: failed_count,
        }));
        let prepared: std::result::Result<(ImportSource, Option<PathBuf>), PrepFailure> = if item.is_video {
            prepare_apple_video_source(&item, cancel.clone())
                .map(|(source, dir)| (source, Some(dir)))
        } else {
            prepare_apple_photo_source(&item, cancel.clone()).map(|source| (source, None))
        };
        let (source, tmp_dir) = match prepared {
            Ok(value) => value,
            Err(PrepFailure::Canceled) => break,
            Err(PrepFailure::CloudOnly) => {
                failed_count += 1;
                report.failed.push((
                    item.filename.clone(),
                    crate::i18n::t("原件在 iCloud 云端，联网后重试").to_string(),
                ));
                continue;
            }
            Err(PrepFailure::Failed(message)) => {
                failed_count += 1;
                report.failed.push((item.filename.clone(), message));
                continue;
            }
        };
        let outcome = backend.import_cancelable(vec![source], cancel.as_ref(), &mut |_| {});
        if let Some(dir) = tmp_dir {
            let _ = std::fs::remove_dir_all(dir);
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

/// 写入缓存文件（先写同目录临时文件再改名，避免半截文件被 UI 读取），写后按需轻量裁剪。
pub(super) fn write_cache_file(dest: &Path, bytes: &[u8]) -> std::result::Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            crate::i18n::tf("创建缓存目录失败：{}", &[("0", e.to_string())])
        })?;
    }
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut tmp = dest.as_os_str().to_os_string();
    tmp.push(format!(".{seq}.tmp"));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        crate::i18n::tf("写入缓存失败：{}", &[("0", e.to_string())])
    })?;
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        crate::i18n::tf("替换缓存失败：{}", &[("0", e.to_string())])
    })?;
    fullfold_core::cache::trim_after_cache_write(dest, Some(dest));
    if !dest.is_file() {
        return Err(crate::i18n::t("缓存文件写入后丢失").to_string());
    }
    Ok(())
}

/// 外部文件夹 / Obsidian 扫描出的视频补齐时长、宽高（探测失败保持 0，UI 自动降级）。
pub(super) fn enrich_folder_video_metadata(
    gallery: &mut fullfold_core::quiet_gallery::QuietGallery,
    root: &Path,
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
