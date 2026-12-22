//! Eagle `.library` 一键全量迁入的预检（只读解析元数据与流式哈希，不写 Eagle 库）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::api::Result;
use crate::eagle_library::EagleLibrary;
use crate::folder_import::{
    EagleScan, ScanFolderLine, available_disk_space, cloud_placeholder_reason, push_issue,
};

/// 对 Eagle `.library` 做只读预检：统计可见素材、体积、重复预估与回收站跳过数。
///
/// 不修改 Eagle 库任何文件，不写缓存；取消通过 `cancel` 旗标尽快返回 `Canceled`。
pub fn scan_eagle_library(
    library_root: &Path,
    existing_shas: &BTreeSet<String>,
    target_root: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str),
) -> Result<EagleScan> {
    let library = EagleLibrary::open(library_root)?;
    let catalog = library.load_catalog_with_progress(|_| !cancel.load(Ordering::Relaxed))?;
    let info = catalog.info();
    let stats = catalog.stats();
    let mut scan = EagleScan {
        library_name: info.name.clone(),
        skipped_deleted: stats.skipped_deleted,
        skipped_other: stats.skipped_protected
            + stats.skipped_hidden
            + stats.skipped_unsupported
            + stats.skipped_invalid,
        ..Default::default()
    };
    let mut per_folder: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen_hashes: BTreeSet<String> = BTreeSet::new();
    for asset in catalog.assets() {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::api::CoreError::Canceled);
        }
        progress(&asset.name);
        let Some(path) = asset.original_path.as_deref() else {
            push_issue(&mut scan.issues, asset.name.clone(), "原图缺失或未下载");
            scan.skipped_other += 1;
            continue;
        };
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) => {
                push_issue(&mut scan.issues, asset.name.clone(), crate::folder_import::friendly_io_reason(&error));
                scan.skipped_files_extra();
                continue;
            }
        };
        if let Some(reason) = cloud_placeholder_reason(path, &meta) {
            push_issue(&mut scan.issues, asset.name.clone(), reason);
            scan.skipped_files_extra();
            continue;
        }
        if meta.len() == 0 {
            push_issue(&mut scan.issues, asset.name.clone(), "文件为空");
            scan.skipped_files_extra();
            continue;
        }
        scan.media_files += 1;
        scan.total_bytes = scan.total_bytes.saturating_add(meta.len());
        let folder_key = asset
            .folder_paths
            .first()
            .cloned()
            .unwrap_or_default();
        *per_folder.entry(folder_key).or_insert(0) += 1;
        match crate::sync_manifest::sha256_file_streaming(path, crate::sync_manifest::STREAM_BUFFER_BYTES) {
            Ok((_, sha256)) => {
                let duplicate = existing_shas.contains(&sha256) || !seen_hashes.insert(sha256);
                if duplicate {
                    scan.estimated_duplicates += 1;
                }
            }
            Err(error) => {
                push_issue(&mut scan.issues, asset.name.clone(), crate::folder_import::friendly_io_reason(&error));
                scan.skipped_files_extra();
            }
        }
    }
    scan.folders = per_folder
        .into_iter()
        .map(|(name, count)| ScanFolderLine { name, count })
        .collect();
    scan.required_bytes = scan.total_bytes.saturating_add(16 * 1024 * 1024);
    scan.free_bytes = available_disk_space(target_root);
    scan.insufficient_space = scan
        .free_bytes
        .is_some_and(|free| free < scan.required_bytes);
    Ok(scan)
}

impl EagleScan {
    /// 预检阶段额外发现的坏文件 / 云占位：计入跳过数，不拔高为致命错误。
    fn skipped_files_extra(&mut self) {
        self.skipped_other += 1;
    }
}
