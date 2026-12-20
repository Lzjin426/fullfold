//! iCloud 照片与本地视频封面相关的后台任务实现（在独立有界工作池中执行）。

#![cfg(not(target_family = "wasm"))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
pub(crate) use super::apple_import::{
    PrepFailure, prepare_apple_photo_source_with, prepare_live_photo_companion_video_with,
};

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
        return super::apple_thumb::apple_thumb_result(&local_id, px, cache_root, cancel);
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
    let result = match outcome {
        ThumbOutcome::Ready(bytes) => match write_cache_file(&dest, &bytes) {
            Ok(()) => AppleFetchOutcome::Ready(dest),
            Err(message) => AppleFetchOutcome::Failed(message),
        },
        ThumbOutcome::CloudOnly => AppleFetchOutcome::CloudOnly,
        ThumbOutcome::TimedOut(message) | ThumbOutcome::Busy(message) => {
            AppleFetchOutcome::Failed(message)
        }
        ThumbOutcome::Failed(message) => AppleFetchOutcome::Failed(message),
        ThumbOutcome::Canceled => AppleFetchOutcome::Canceled,
    };
    let _ = tx.send(Msg::ApplePhotosPreview {
        local_id,
        generation,
        result,
    });
}

fn video_dest_with_actual_ext(dest: PathBuf, filename: &str) -> PathBuf {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .filter(|ext| fullfold_core::quiet_gallery::is_video_ext(ext))
        .unwrap_or_else(|| "mov".to_string());
    dest.with_extension(ext)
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

fn send_live_result(
    tx: &MsgSink,
    local_id: String,
    generation: u64,
    result: AppleFetchOutcome,
) {
    let _ = tx.send(Msg::ApplePhotosLiveVideoPrepared {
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
    let before = crate::platform::apple_photos::authorization_status();
    if !before.can_read() {
        let _ = tx.send(Msg::ApplePhotosRead {
            repo_id,
            generation,
            permission: before,
            result: None,
        });
        return;
    }
    let started = std::time::Instant::now();
    let outcome = crate::platform::apple_photos::fetch_assets_cancellable(Some(cancel.as_ref()))
        .map(|assets| QuietGalleryOutcome {
            root,
            gallery: fullfold_core::apple_photos::gallery_from_assets(assets),
            scan_ms: started.elapsed().as_millis() as u64,
            cache_used: false,
            eagle_folders: None,
        });
    if cancel.load(Ordering::Relaxed) {
        let _ = tx.send(Msg::QuietGalleryCanceled {
            repo_id,
            generation,
        });
        return;
    }
    let outcome = outcome.and_then(|outcome| {
        if apple_scan_scope_matches(before, &outcome.gallery, |ids| {
            crate::platform::apple_photos::limited_scope_matches(ids)
        }) {
            Ok(outcome)
        } else {
            Err(apple_scope_changed_message())
        }
    });
    let permission = crate::platform::apple_photos::authorization_status();
    let result = permission.can_read().then(|| {
        if before == permission {
            outcome
        } else {
            Err(apple_scope_changed_message())
        }
    });
    let _ = tx.send(Msg::ApplePhotosRead {
        repo_id,
        generation,
        permission,
        result,
    });
}

fn apple_scope_changed_message() -> String {
    crate::i18n::t("照片访问范围可能已变化，请重试").to_string()
}

/// Limited 的新扫描必须核对它实际准备发布的清单。全库授权不额外枚举。
pub(crate) fn apple_scan_scope_matches(
    permission: fullfold_core::apple_photos::PhotoPermission,
    gallery: &fullfold_core::quiet_gallery::QuietGallery,
    scope_matches: impl FnOnce(&[String]) -> Option<bool>,
) -> bool {
    if !permission.is_limited() {
        return permission.can_read();
    }
    let ids: Vec<_> = gallery
        .uncategorized
        .iter()
        .map(|image| image.source_id.clone())
        .collect();
    apple_check_is_unchanged(permission, permission, Some(&ids), scope_matches)
}

/// 权限核验是否已证明“仍获授权且可见集合未变”。
///
/// - 权限枚举变化或不可读：未证明；
/// - Limited：必须拿到已见 ID，且数量与逐个存在性都吻合；无已见 ID（首扫/未知）一律不算未变；
/// - Authorized：状态不变即授权范围未变（全库）。
pub(crate) fn apple_check_is_unchanged(
    permission: fullfold_core::apple_photos::PhotoPermission,
    previous: fullfold_core::apple_photos::PhotoPermission,
    limited_ids: Option<&[String]>,
    scope_matches: impl FnOnce(&[String]) -> Option<bool>,
) -> bool {
    if permission != previous || !permission.can_read() {
        return false;
    }
    if !permission.is_limited() {
        return true;
    }
    let Some(ids) = limited_ids else {
        return false;
    };
    scope_matches(ids) == Some(true)
}

/// 分发 Apple 照片相关后台任务（由独立 `ApplePool` 工作线程调用）。
pub(super) fn run_job(tx: &MsgSink, backend: Option<&SharedBackend>, job: Job) {
    use crate::platform::apple_photos::ThumbOutcome;
    match job {
        Job::ApplePhotosCheck { repo_id, generation, epoch, previous, limited_ids } => {
            let permission = crate::platform::apple_photos::authorization_status();
            let scope_unchanged = apple_check_is_unchanged(
                permission,
                previous,
                limited_ids.as_deref(),
                |ids| crate::platform::apple_photos::limited_scope_matches(ids),
            );
            let latest = if permission == previous && permission.is_limited() {
                crate::platform::apple_photos::authorization_status()
            } else {
                permission
            };
            let unchanged = scope_unchanged && latest == permission;
            let _ = tx.send(Msg::ApplePhotosChecked {
                repo_id, generation, epoch, result: Some((latest, unchanged)),
            });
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
        Job::ApplePhotosAutoThumb {
            local_id,
            px,
            generation,
            cancel,
        } => {
            super::apple_thumb::run_auto_thumb_job(tx, local_id, px, generation, cancel);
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
            filename,
            dest,
            generation,
            cancel,
        } => {
            let actual_name = crate::platform::apple_photos::original_filename(&local_id)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(filename);
            let dest = video_dest_with_actual_ext(dest, &actual_name);
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if dest.is_file() {
                send_video_result(tx, local_id, generation, AppleFetchOutcome::Ready(dest));
                return;
            }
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
                ThumbOutcome::TimedOut(message) | ThumbOutcome::Busy(message) => {
                    let _ = std::fs::remove_file(&dest);
                    AppleFetchOutcome::Failed(message)
                }
                ThumbOutcome::Failed(message) => {
                    let _ = std::fs::remove_file(&dest);
                    AppleFetchOutcome::Failed(message)
                }
            };
            send_video_result(tx, local_id, generation, result);
        }
        Job::ApplePhotosLiveVideo {
            local_id,
            dest,
            generation,
            cancel,
        } => {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if dest.is_file() {
                send_live_result(tx, local_id, generation, AppleFetchOutcome::Ready(dest));
                return;
            }
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let outcome = crate::platform::apple_photos::export_live_photo_video(
                &local_id,
                &dest,
                Some(cancel.clone()),
            );
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let result = match outcome {
                ThumbOutcome::Ready(_) if dest.is_file() => {
                    fullfold_core::cache::trim_after_cache_write(&dest, Some(&dest));
                    if dest.is_file() {
                        AppleFetchOutcome::Ready(dest)
                    } else {
                        AppleFetchOutcome::Failed(crate::i18n::t("原件写入失败").to_string())
                    }
                }
                ThumbOutcome::Ready(_) => {
                    AppleFetchOutcome::Failed(crate::i18n::t("原件写入失败").to_string())
                }
                ThumbOutcome::CloudOnly => AppleFetchOutcome::CloudOnly,
                ThumbOutcome::Canceled => return,
                ThumbOutcome::TimedOut(message) | ThumbOutcome::Busy(message) => {
                    AppleFetchOutcome::Failed(message)
                }
                ThumbOutcome::Failed(message) => AppleFetchOutcome::Failed(message),
            };
            send_live_result(tx, local_id, generation, result);
        }
        Job::ApplePhotosAlbums { repo_id, generation, epoch, limited_ids, cancel } => {
            let result = crate::platform::apple_photos::fetch_albums_cancellable(limited_ids.as_deref(), Some(cancel.as_ref()));
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(Msg::ApplePhotosAlbums { repo_id, generation, epoch, result });
            }
        }
        Job::ApplePhotosImport {
            items,
            folder,
            cancel,
        } => super::apple_import::run_apple_import(tx, backend, items, folder, cancel),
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
            force_reload: _,
        } => {
            debug_assert_eq!(
                kind,
                fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            );
            run_apple_scan(tx, repo_id, generation, root, cancel);
        }
        Job::ExternalRepoCountScan {
            repo_id,
            apple_stamp,
            root: _,
            cache: _,
            kind,
        } => {
            debug_assert_eq!(
                kind,
                fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            );
            let result = Ok(apple_stamp.and_then(|(epoch, _)| {
                use crate::platform::apple_photos;
                if apple_photos::foreground_epoch() != epoch {
                    return None;
                }
                let before = apple_photos::authorization_status();
                let count = apple_photos::asset_count_lightweight();
                count.filter(|_| before == apple_photos::authorization_status())
            }));
            let _ = tx.send(Msg::ExternalRepoCountScanned { repo_id, apple_stamp, result });
        }
        _ => unreachable!("job dispatched to wrong apple worker"),
    }
}

/// 写入缓存文件（先写同目录临时文件再改名，避免半截文件被 UI 读取），写后按需轻量裁剪。
pub(crate) fn write_cache_file(dest: &Path, bytes: &[u8]) -> std::result::Result<(), String> {
    crate::platform::apple_photos::write_cache_file(dest, bytes)
}

/// 进程内有限的视频元数据缓存：同一文件（路径 + mtime + 大小）未变化时不再重复 AVFoundation 探测。
fn cached_video_meta(
    path: &Path,
    mtime: i64,
    size: u64,
) -> Option<crate::platform::media_probe::VideoMeta> {
    static CACHE: OnceLock<
        Mutex<HashMap<(PathBuf, i64, u64), Option<crate::platform::media_probe::VideoMeta>>>,
    > = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (path.to_path_buf(), mtime, size);
    if let Ok(guard) = cache.lock()
        && let Some(meta) = guard.get(&key).copied()
    {
        return meta;
    }
    let meta = crate::platform::media_probe::probe_video(path);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 4096 {
            guard.clear();
        }
        guard.insert(key, meta);
    }
    meta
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
        if let Some(meta) = cached_video_meta(&abs, image.mtime, image.size) {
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
