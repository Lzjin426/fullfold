//! Apple / iCloud 照片导入本地图库：保留 GIF/WebP/APNG 动图原件字节、支持 Live Photo
//! 伴生视频导入，静态 HEIC/AVIF 按需转码对齐扩展名。

#![cfg(not(target_family = "wasm"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;

static IMPORT_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = IMPORT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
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
        "jpg" | "jpeg" | "png" | "apng" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico"
    )
}

fn outcome_failure(outcome: crate::platform::apple_photos::ThumbOutcome) -> PrepFailure {
    use crate::platform::apple_photos::ThumbOutcome;
    match outcome {
        ThumbOutcome::CloudOnly => PrepFailure::CloudOnly,
        ThumbOutcome::Canceled => PrepFailure::Canceled,
        ThumbOutcome::TimedOut(message) | ThumbOutcome::Busy(message) => {
            PrepFailure::Failed(message)
        }
        ThumbOutcome::Failed(message) => PrepFailure::Failed(message),
        ThumbOutcome::Ready(_) => {
            PrepFailure::Failed(crate::i18n::t("照片数据为空").to_string())
        }
    }
}

/// 准备单张 Apple 照片导入源：原生支持格式（含 GIF/WebP/APNG 真动图）优先导出真正原件并保留多帧字节；
/// HEIC/HEIF/AVIF 等转码为最大分辨率 JPEG，并把文件名扩展名对齐到真实字节格式（如 `.HEIC` → `.jpg`）。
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
    use crate::platform::apple_photos::{
        AnimatedOriginalAction, ThumbOutcome, align_import_filename_with_bytes,
        classify_animated_original, preserved_import_filename,
    };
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
                    // 真动图原件（GIF / 动效 WebP / APNG）直接保留完整原字节与对齐扩展名，绝不压成静态 JPEG。
                    if let Some(action @ AnimatedOriginalAction::PreserveBytes { .. }) =
                        classify_animated_original(&item.filename, &bytes)
                    {
                        let filename = preserved_import_filename(&item.filename, action);
                        return Ok(ImportSource::Bytes { bytes, filename });
                    }
                    if let Some(filename) = align_import_filename_with_bytes(&item.filename, &bytes)
                    {
                        return Ok(ImportSource::Bytes { bytes, filename });
                    }
                }
                // 原件内容与扩展名不一致或 core 暂不支持直存（如动效 AVIF）：落回转码安全首帧路径。
            }
            ThumbOutcome::Canceled => {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                return Err(PrepFailure::Canceled);
            }
            // 原件导出云端/本地失败或未落盘：一律安全回退到转码路径。
            ThumbOutcome::CloudOnly
            | ThumbOutcome::TimedOut(_)
            | ThumbOutcome::Busy(_)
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
            let filename = align_import_filename_with_bytes(&item.filename, &bytes).ok_or_else(
                || PrepFailure::Failed(crate::i18n::t("照片转码结果无法识别").to_string()),
            )?;
            Ok(ImportSource::Bytes { bytes, filename })
        }
        other => Err(outcome_failure(other)),
    }
}

/// Live Photo 伴生视频准备结果：成功或明确不可用（带可展示原因），主图仍可独立入库。
pub(crate) enum LiveCompanionVideo {
    Ready(ImportSource, PathBuf),
    Unavailable(String),
}

/// 准备 Live Photo 伴生 `.mov` 视频导入源：成功返回 `Ready`，云端/超时/忙/失败返回
/// `Unavailable(原因)` 供导入汇总提示部分成功并支持重试；取消返回 `Err(Canceled)`。
pub(crate) fn prepare_live_photo_companion_video_with<F, P, J>(
    item: &AppleImportItem,
    cancel: Arc<AtomicBool>,
    export_paired: F,
    probe: P,
    poster_jpeg: J,
) -> std::result::Result<LiveCompanionVideo, PrepFailure>
where
    F: FnOnce(&str, &Path, Option<Arc<AtomicBool>>) -> crate::platform::apple_photos::ThumbOutcome,
    P: FnOnce(&Path) -> Option<crate::platform::media_probe::VideoMeta>,
    J: FnOnce(&Path, u32) -> Option<Vec<u8>>,
{
    use crate::platform::apple_photos::{ThumbOutcome, live_photo_import_plan};
    if canceled(Some(cancel.as_ref())) {
        return Err(PrepFailure::Canceled);
    }
    let plan = live_photo_import_plan(&item.filename);
    let tmp_dir = unique_temp_dir("live-video");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let video_tmp = tmp_dir.join("paired.mov");
    match export_paired(&item.local_id, &video_tmp, Some(cancel.clone())) {
        ThumbOutcome::Ready(_) if video_tmp.is_file() => {
            if canceled(Some(cancel.as_ref())) {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                return Err(PrepFailure::Canceled);
            }
            let size = std::fs::metadata(&video_tmp).map(|meta| meta.len()).unwrap_or(0);
            if size == 0 {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                return Ok(LiveCompanionVideo::Unavailable(
                    "导出的伴生视频为空".to_string(),
                ));
            }
            if size > fullfold_core::MAX_LIVE_VIDEO_BYTES {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                return Ok(LiveCompanionVideo::Unavailable(format!(
                    "伴生视频超过 {}MB 大小上限",
                    fullfold_core::MAX_LIVE_VIDEO_BYTES / (1024 * 1024)
                )));
            }
            let meta = probe(&video_tmp);
            let poster_tmp = tmp_dir.join("poster.jpg");
            let poster = poster_jpeg(&video_tmp, 512).and_then(|bytes| {
                std::fs::write(&poster_tmp, bytes)
                    .ok()
                    .map(|_| poster_tmp.clone())
            });
            Ok(LiveCompanionVideo::Ready(
                ImportSource::LocalVideo {
                    path: video_tmp,
                    filename: plan.companion_video_filename,
                    poster,
                    duration_ms: meta.map(|m| m.duration_ms).unwrap_or(0),
                    width: meta.map(|m| m.width).unwrap_or(item.width),
                    height: meta.map(|m| m.height).unwrap_or(item.height),
                },
                tmp_dir,
            ))
        }
        ThumbOutcome::Canceled => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Err(PrepFailure::Canceled)
        }
        ThumbOutcome::CloudOnly => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Ok(LiveCompanionVideo::Unavailable(
                "原件在 iCloud 云端，联网后可重试".to_string(),
            ))
        }
        ThumbOutcome::TimedOut(_) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Ok(LiveCompanionVideo::Unavailable(
                "读取超时，可稍后重试".to_string(),
            ))
        }
        ThumbOutcome::Busy(_) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Ok(LiveCompanionVideo::Unavailable(
                "照片库正忙，可稍后重试".to_string(),
            ))
        }
        ThumbOutcome::Failed(message) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Ok(LiveCompanionVideo::Unavailable(if message.trim().is_empty() {
                "照片库未能导出伴生视频".to_string()
            } else {
                message
            }))
        }
        ThumbOutcome::Ready(_) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Ok(LiveCompanionVideo::Unavailable(
                "导出结果缺少伴生视频文件".to_string(),
            ))
        }
    }
}

fn prepare_live_photo_companion_video(
    item: &AppleImportItem,
    cancel: Arc<AtomicBool>,
) -> std::result::Result<LiveCompanionVideo, PrepFailure> {
    prepare_live_photo_companion_video_with(
        item,
        cancel,
        |local_id, dest, cancel| {
            crate::platform::apple_photos::export_live_photo_video(local_id, dest, cancel)
        },
        crate::platform::media_probe::probe_video,
        crate::platform::media_probe::video_poster_jpeg,
    )
}

/// 将实况伴生视频缺失记为部分失败：静态主图已入库，但汇总与进度明确显示未完整保存。
fn note_live_companion_partial_failure(
    report: &mut ImportReport,
    failed_count: &mut usize,
    filename: &str,
    reason: &str,
) {
    *failed_count += 1;
    report.failed.push((
        format!("{filename}（已存静态图）"),
        format!("实况伴生视频未保存：{reason}"),
    ));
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
        ThumbOutcome::TimedOut(message) | ThumbOutcome::Busy(message) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Err(PrepFailure::Failed(message))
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

pub(super) fn run_apple_import(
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
    for (index, mut item) in items.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(actual) = crate::platform::apple_photos::original_filename(&item.local_id)
            .filter(|name| !name.trim().is_empty())
        {
            item.filename = actual;
        }
        let _ = tx.send(Msg::ImportProgress(ImportProgress {
            done: index,
            total,
            current: item.filename.clone(),
            duplicates: report.duplicates,
            failed: failed_count,
        }));
        let prepared: std::result::Result<(ImportSource, Option<PathBuf>), PrepFailure> =
            if item.is_video {
                prepare_apple_video_source(&item, cancel.clone())
                    .map(|(source, dir)| (source, Some(dir)))
            } else {
                prepare_apple_photo_source(&item, cancel.clone()).map(|source| (source, None))
            };
        let (mut source, tmp_dir) = match prepared {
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
        // Live Photo 伴生 `.mov` 与静态图合并为同一条实况素材：伴生缺失/云端不可用时
        // 主图仍按静态图入库，但必须在导入汇总中明确记为部分失败并可重试补齐。
        let mut live_tmp_dir: Option<PathBuf> = None;
        let mut live_companion_failure: Option<String> = None;
        if !item.is_video
            && !cancel.load(Ordering::Relaxed)
            && crate::platform::apple_photos::is_live_photo(&item.local_id)
        {
            match prepare_live_photo_companion_video(&item, cancel.clone()) {
                Ok(LiveCompanionVideo::Ready(live_source, video_dir)) => {
                    if let ImportSource::LocalVideo { path, filename, .. } = live_source {
                        source = source.with_live_video(path, filename);
                        live_tmp_dir = Some(video_dir);
                    } else {
                        let _ = std::fs::remove_dir_all(video_dir);
                    }
                }
                Ok(LiveCompanionVideo::Unavailable(reason)) => {
                    live_companion_failure = Some(reason);
                }
                Err(PrepFailure::Canceled) => {
                    if let Some(dir) = tmp_dir {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                    break;
                }
                Err(PrepFailure::Failed(reason)) => {
                    live_companion_failure = Some(reason);
                }
                Err(PrepFailure::CloudOnly) => {
                    live_companion_failure =
                        Some("原件在 iCloud 云端，联网后可重试".to_string());
                }
            }
        }
        let src = format!(
            "{}{}",
            fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX,
            item.local_id
        );
        let outcome =
            backend.import_cancelable(vec![source.with_source_path(src)], cancel.as_ref(), &mut |_| {});
        if let Some(dir) = tmp_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some(dir) = live_tmp_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some(reason) = live_companion_failure {
            if outcome.as_ref().is_ok_and(|single| single.imported + single.duplicates > 0) {
                note_live_companion_partial_failure(
                    &mut report,
                    &mut failed_count,
                    &item.filename,
                    &reason,
                );
            }
        }
        match outcome {
            Ok(single) => {
                report.imported += single.imported;
                report.imported_ids.extend(single.imported_ids);
                report.duplicates += single.duplicates;
                failed_count += single.failed.len();
                report.failed.extend(single.failed);
            }
            Err(e) => {
                failed_count += 1;
                report.failed.push((item.filename.clone(), e.to_string()));
                continue;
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

#[cfg(test)]
#[path = "../../tests/unit/apple_import_and_recapture_tests.rs"]
mod import_and_recapture_tests;
