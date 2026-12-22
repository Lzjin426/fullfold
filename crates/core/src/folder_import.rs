//! 本地多层文件夹导入与 Eagle 全量迁入的共享类型、预检与流式 I/O 原语。
//!
//! - 预检与导入都递归遍历目录：跳过隐藏/系统垃圾文件与符号链接，绝不跟随符号链接；
//! - 复制一律「流式读取 → 写 staging → 边读边算 SHA-256」，单文件 2 MiB 缓冲，禁止整文件读入；
//! - 原文件只读打开，永不修改、移动或删除；取消只停止剩余任务，不整批回滚已成功项。

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::api::{CoreError, FolderId, ItemId, Result};
use crate::sync_manifest::STREAM_BUFFER_BYTES;

/// 迁移 / 导出任务的阶段（供界面显示当前步骤与进度条）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationPhase {
    /// 预检扫描。
    Scanning,
    /// 流式复制与入库。
    Copying,
    /// 写入元数据 / 渲染 Markdown。
    Metadata,
    /// 校验（校验和 / 文件复核）。
    Verifying,
    /// 打包（可选 ZIP）。
    Packaging,
    /// 完成。
    Done,
}

/// 迁移 / 导出进度快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationProgress {
    /// 当前阶段。
    pub phase: MigrationPhase,
    /// 已处理项数。
    pub done: usize,
    /// 总项数（未知时为 0）。
    pub total: usize,
    /// 当前处理项名称（仅文件名/相对路径，不含本机绝对路径）。
    pub current: String,
    /// 已成功数。
    pub imported: usize,
    /// 已跳过重复数。
    pub skipped_duplicates: usize,
    /// 已失败/跳过不支持数。
    pub failed: usize,
    /// 是否正在取消。
    pub canceling: bool,
}

impl Default for MigrationPhase {
    fn default() -> Self {
        Self::Scanning
    }
}

/// 迁移明细中的一条问题记录（失败 / 跳过原因用大白话）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationIssue {
    /// 相对路径或文件名（不暴露本机绝对路径）。
    pub name: String,
    /// 可直接展示给用户的原因。
    pub reason: String,
}

/// 迁移结果汇总；取消或部分失败时已成功项保留。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// 成功入库条目数。
    pub imported: usize,
    /// 因内容 SHA-256 重复而跳过的条目数。
    pub skipped_duplicates: usize,
    /// 因格式不支持 / 云端占位 / 原图缺失而温和跳过的条目数。
    pub skipped_unsupported: usize,
    /// 因损坏、权限或读写失败而未导入的条目数。
    pub failed: usize,
    /// Eagle 回收站条目跳过数（默认跳过 `isDeleted: true`）。
    pub skipped_deleted: usize,
    /// 新增条目 ID（按处理顺序）。
    pub imported_ids: Vec<ItemId>,
    /// 失败与跳过明细（含不支持与云占位原因）。
    pub issues: Vec<MigrationIssue>,
    /// 用户取消后为 `true`；已导入条目保留，不整批回滚。
    pub canceled: bool,
    /// 本次新建的文件夹数量。
    pub folders_created: usize,
    /// 结果目录：导入为图库根目录，导出为实际导出包目录。
    pub result_dir: PathBuf,
    /// 耗时毫秒。
    pub elapsed_ms: u64,
}

/// 预检摘要中的一个文件夹行（相对目录名与媒体文件数）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanFolderLine {
    /// 相对目录路径（根目录为空串）。
    pub name: String,
    /// 该目录（不含子目录）内的待导入媒体文件数。
    pub count: usize,
}

/// 本地文件夹导入预检结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderScan {
    /// 源根目录。
    pub root: PathBuf,
    /// 相对目录与文件数。
    pub folders: Vec<ScanFolderLine>,
    /// 可导入媒体文件数。
    pub media_files: usize,
    /// 可导入媒体文件总字节数。
    pub total_bytes: u64,
    /// 重复项预估（批内 + 与现有图库内容哈希相同）。
    pub estimated_duplicates: usize,
    /// 不支持 / 云端占位 / 损坏而跳过的文件数。
    pub skipped_files: usize,
    /// 预检明细。
    pub issues: Vec<MigrationIssue>,
    /// 目标卷可用空间（字节）；平台不支持时为 `None`。
    pub free_bytes: Option<u64>,
    /// 预计需要的目标磁盘空间（字节）。
    pub required_bytes: u64,
    /// 目标磁盘空间不足，应拦截开始导入。
    pub insufficient_space: bool,
}

/// Eagle 全量迁入预检结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EagleScan {
    /// 图库显示名（`.library` 后缀已去掉）。
    pub library_name: String,
    /// 可见文件夹路径与文件数。
    pub folders: Vec<ScanFolderLine>,
    /// 可导入素材数。
    pub media_files: usize,
    /// 可导入素材总字节数。
    pub total_bytes: u64,
    /// 重复项预估。
    pub estimated_duplicates: usize,
    /// 默认跳过的 Eagle 回收站条目数。
    pub skipped_deleted: usize,
    /// 受保护 / 隐藏 / 不支持 / 无效而跳过的条目数。
    pub skipped_other: usize,
    /// 预检明细。
    pub issues: Vec<MigrationIssue>,
    /// 目标卷可用空间（字节）。
    pub free_bytes: Option<u64>,
    /// 预计需要空间（字节）。
    pub required_bytes: u64,
    /// 目标磁盘空间不足。
    pub insufficient_space: bool,
}

/// 本地多层文件夹导入选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderImportOptions {
    /// 待导入的源目录（只读）。
    pub source_root: PathBuf,
    /// 保留多层文件夹层级（默认开）。
    pub preserve_folders: bool,
    /// 自动跳过重复项（默认开）；关闭时重复项仍不重复复制，但合并目标文件夹关联。
    pub skip_duplicates: bool,
    /// 可选目标父文件夹（默认根级）。
    pub target_parent: Option<FolderId>,
}

impl FolderImportOptions {
    /// 默认选项：保留层级、跳过重复、根级挂载。
    pub fn new(source_root: impl Into<PathBuf>) -> Self {
        Self {
            source_root: source_root.into(),
            preserve_folders: true,
            skip_duplicates: true,
            target_parent: None,
        }
    }
}

/// Eagle 一键全量迁入选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagleImportOptions {
    /// Eagle `.library` 根目录（严格只读）。
    pub library_root: PathBuf,
    /// 迁移根文件夹名；缺省使用 Eagle 库名（去掉 `.library`）。
    pub root_name: Option<String>,
    /// 自动跳过重复项（默认开）。
    pub skip_duplicates: bool,
    /// 跳过 Eagle 回收站条目（`isDeleted: true`）；默认开。
    pub skip_deleted: bool,
    /// 可选目标父文件夹（默认根级）。
    pub target_parent: Option<FolderId>,
}

impl EagleImportOptions {
    /// 默认选项：以 Eagle 库名为根文件夹、跳过回收站与重复项。
    pub fn new(library_root: impl Into<PathBuf>) -> Self {
        Self {
            library_root: library_root.into(),
            root_name: None,
            skip_duplicates: true,
            skip_deleted: true,
            target_parent: None,
        }
    }
}

/// 预检最大保留的问题明细条数（防止异常大目录把明细无限撑大）。
pub const MAX_ISSUES: usize = 2_000;

/// 明细列表的截断写入：超过上限后只保留前 `MAX_ISSUES` 条并补充一条汇总。
pub(crate) fn push_issue(issues: &mut Vec<MigrationIssue>, name: impl Into<String>, reason: impl Into<String>) {
    if issues.len() < MAX_ISSUES {
        issues.push(MigrationIssue {
            name: name.into(),
            reason: reason.into(),
        });
    } else if issues.len() == MAX_ISSUES {
        issues.push(MigrationIssue {
            name: String::new(),
            reason: "明细过多，其余同类项已省略".to_string(),
        });
    }
}

/// 系统垃圾 / 隐藏文件名判定：命中时静默跳过，不进入下载与明细。
pub fn is_junk_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('.')
        || matches!(
            lower.as_str(),
            "thumbs.db" | "desktop.ini" | "ehthumbs.db" | "$recycle.bin"
        )
}

/// 云端占位文件判定（不读取内容）：iCloud `.icloud` 占位与 Windows 云占位属性。
pub fn cloud_placeholder_reason(path: &Path, meta: &fs::Metadata) -> Option<&'static str> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".icloud") || name.ends_with(".icloud.metadata") {
        return Some("云端占位未下载（iCloud）");
    }
    if is_windows_cloud_placeholder(meta) {
        return Some("云端占位未下载（OneDrive / iCloud）");
    }
    None
}

#[cfg(target_os = "windows")]
fn is_windows_cloud_placeholder(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    meta.file_attributes()
        & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

#[cfg(not(target_os = "windows"))]
fn is_windows_cloud_placeholder(_meta: &fs::Metadata) -> bool {
    false
}

/// 把 I/O 错误翻译成温和的大白话原因（不暴露绝对路径）。
pub fn friendly_io_reason(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::PermissionDenied => "权限不足，无法读取".to_string(),
        io::ErrorKind::NotFound => "文件不存在或已被移动".to_string(),
        io::ErrorKind::InvalidData => "文件损坏，无法读取".to_string(),
        _ => match error.raw_os_error() {
            #[cfg(unix)]
            Some(code) if code == 2 => "文件不存在或已被移动".to_string(),
            _ => "读写失败，文件可能被占用".to_string(),
        },
    }
}

/// 把核心错误翻译成适合结果明细的大白话原因。
pub fn friendly_core_reason(error: &CoreError) -> String {
    match error {
        CoreError::NotFound(message) => message.clone(),
        CoreError::Io(error) => friendly_io_reason(error),
        CoreError::Unsupported(message) => message.clone(),
        CoreError::Corrupt(message) => format!("文件损坏，无法读取（{message}）"),
        CoreError::Locked(message) => format!("被占用：{message}"),
        CoreError::Canceled => "已取消".to_string(),
    }
}

/// 流式复制文件并同时计算完整 SHA-256（2 MiB 缓冲，边读边算，绝不整文件读入）。
///
/// 目标文件在失败或取消时会被清理；成功时返回 `(字节数, 小写十六进制 SHA-256)`。
pub fn stream_copy_and_hash(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<(u64, String)> {
    let mut reader = File::open(source)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut writer = File::create(destination)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; STREAM_BUFFER_BYTES];
    let mut total = 0u64;
    let result = (|| -> Result<(u64, String)> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(CoreError::Canceled);
            }
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            writer.write_all(&buffer[..read])?;
            hasher.update(&buffer[..read]);
            total += read as u64;
        }
        writer.sync_all()?;
        Ok((total, hex_lower(&hasher.finalize())))
    })();
    drop(writer);
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}

/// 小写十六进制编码。
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}


/// 是否是可导入的图片/视频扩展名（与现有本地导入支持范围一致）。
pub fn is_supported_media_ext(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    crate::backend::is_supported_ext(&lower) || crate::quiet_gallery::is_video_ext(&lower)
}

/// 是否是已知但当前不支持的媒体格式（HEIC / AVIF / RAW 等）。
pub fn is_known_unsupported_ext(ext: &str) -> bool {
    crate::backend::is_known_unsupported(&ext.to_ascii_lowercase())
}

/// 遍历本地目录预检：统计可导入媒体、体积、重复项预估与问题明细；不写盘、不读整文件。
pub fn scan_folder(
    source_root: &Path,
    existing_shas: &BTreeSet<String>,
    target_root: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str),
) -> Result<FolderScan> {
    let root_meta = fs::symlink_metadata(source_root).map_err(|_| {
        CoreError::NotFound("源文件夹不存在或不可访问".to_string())
    })?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(CoreError::NotFound(
            "源路径不是普通文件夹（符号链接不受支持）".to_string(),
        ));
    }
    let mut scan = FolderScan {
        root: source_root.to_path_buf(),
        ..Default::default()
    };
    let mut per_folder: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut seen_hashes: BTreeSet<String> = BTreeSet::new();
    let mut skipped_unsupported = 0usize;
    let mut skipped_cloud = 0usize;
    let mut failed_read = 0usize;

    let walker = WalkDir::new(source_root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !is_junk_name(&name)
        });
    for entry in walker {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::Canceled);
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                let rel = error
                    .path()
                    .and_then(|path| path.strip_prefix(source_root).ok())
                    .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                push_issue(
                    &mut scan.issues,
                    rel,
                    format!("无法访问目录或文件：{}", friendly_io_reason(&io::Error::other(error.to_string()))),
                );
                failed_read += 1;
                continue;
            }
        };
        let file_type = entry.file_type();
        if file_type.is_symlink() || !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = path
            .strip_prefix(source_root)
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| name.clone());
        progress(&rel);
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) => {
                push_issue(&mut scan.issues, rel, friendly_io_reason(&error));
                failed_read += 1;
                continue;
            }
        };
        if let Some(reason) = cloud_placeholder_reason(path, &meta) {
            push_issue(&mut scan.issues, rel, reason);
            skipped_cloud += 1;
            continue;
        }
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if is_known_unsupported_ext(&ext) {
            push_issue(&mut scan.issues, rel, format!("格式不支持（.{ext}）"));
            skipped_unsupported += 1;
            continue;
        }
        if !is_supported_media_ext(&ext) {
            let reason = if ext.is_empty() {
                "不支持的文件类型".to_string()
            } else {
                format!("不支持的文件类型（.{ext}）")
            };
            push_issue(&mut scan.issues, rel, reason);
            skipped_unsupported += 1;
            continue;
        }
        let bytes = meta.len();
        scan.media_files += 1;
        scan.total_bytes = scan.total_bytes.saturating_add(bytes);
        let parent_rel = Path::new(&rel)
            .parent()
            .map(|parent| parent.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        *per_folder.entry(parent_rel).or_insert(0) += 1;
        match crate::sync_manifest::sha256_file_streaming(path, STREAM_BUFFER_BYTES) {
            Ok((_, sha256)) => {
                let duplicate = existing_shas.contains(&sha256) || !seen_hashes.insert(sha256);
                if duplicate {
                    scan.estimated_duplicates += 1;
                }
            }
            Err(error) => {
                push_issue(&mut scan.issues, rel, friendly_io_reason(&error));
                failed_read += 1;
            }
        }
    }
    scan.folders = per_folder
        .into_iter()
        .map(|(name, count)| ScanFolderLine { name, count })
        .collect();
    scan.skipped_files = skipped_unsupported + skipped_cloud + failed_read;
    scan.required_bytes = scan.total_bytes.saturating_add(16 * 1024 * 1024);
    scan.free_bytes = available_disk_space(target_root);
    scan.insufficient_space = scan
        .free_bytes
        .is_some_and(|free| free < scan.required_bytes);
    Ok(scan)
}

/// 目标路径所在卷可用字节数；平台无法取得时返回 `None`。
pub fn available_disk_space(target: &Path) -> Option<u64> {
    // 相对路径（尤其是尚不存在的单段路径）先转为绝对路径，避免 parent() 得到空路径后提前失败。
    let mut probe = std::path::absolute(target).ok()?;
    loop {
        if probe.exists() {
            break;
        }
        match probe.parent() {
            Some(parent) if !parent.as_os_str().is_empty() && parent != probe => {
                probe = parent.to_path_buf();
            }
            _ => return None,
        }
    }
    probe_free_bytes(&probe)
}

#[cfg(target_os = "windows")]
fn probe_free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory_name: *const u16,
            free_bytes_available: *mut u64,
            total_number_of_bytes: *mut u64,
            total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut free = 0u64;
    // SAFETY: 传入以 NUL 结尾的宽字符路径与有效输出指针。
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(unix)]
fn probe_free_bytes(path: &Path) -> Option<u64> {
    let output = crate::util::child_command("df")
        .args(["-k", &path.to_string_lossy()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().nth(1)?;
    let blocks = line.split_whitespace().nth(3)?.parse::<u64>().ok()?;
    Some(blocks.saturating_mul(1024))
}

#[cfg(not(any(target_os = "windows", unix)))]
fn probe_free_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn tiny_png(color: [u8; 3]) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([color[0], color[1], color[2], 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn junk_and_placeholder_names_are_recognized() {
        assert!(is_junk_name(".DS_Store"));
        assert!(is_junk_name("Thumbs.db"));
        assert!(is_junk_name(".hidden-dir"));
        assert!(!is_junk_name("photo.jpg"));
        let dir = tempfile::tempdir().unwrap();
        let placeholder = dir.path().join("IMG_1.jpg.icloud");
        fs::write(&placeholder, b"placeholder").unwrap();
        let meta = fs::symlink_metadata(&placeholder).unwrap();
        assert_eq!(
            cloud_placeholder_reason(&placeholder, &meta),
            Some("云端占位未下载（iCloud）")
        );
        let normal = dir.path().join("IMG_2.jpg");
        fs::write(&normal, b"data").unwrap();
        let meta = fs::symlink_metadata(&normal).unwrap();
        assert_eq!(cloud_placeholder_reason(&normal, &meta), None);
    }

    #[test]
    fn stream_copy_hashes_and_cancels_without_leaving_partial() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("big.bin");
        let payload: Vec<u8> = (0..(3 * 1024 * 1024 + 17)).map(|i| (i % 251) as u8).collect();
        fs::write(&source, &payload).unwrap();
        let dest = dir.path().join("out").join("copy.bin");
        let cancel = AtomicBool::new(false);
        let (bytes, sha) = stream_copy_and_hash(&source, &dest, &cancel).unwrap();
        assert_eq!(bytes, payload.len() as u64);
        assert_eq!(fs::read(&dest).unwrap(), payload);
        let expected = hex_lower(&Sha256::digest(&payload));
        assert_eq!(sha, expected);

        let canceled = AtomicBool::new(true);
        let dest2 = dir.path().join("out").join("copy2.bin");
        assert!(matches!(
            stream_copy_and_hash(&source, &dest2, &canceled),
            Err(CoreError::Canceled)
        ));
        assert!(!dest2.exists(), "取消后不得留下半成品");
    }

    #[test]
    fn scan_folder_collects_media_duplicates_and_issues() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("a/b")).unwrap();
        let png = tiny_png([10, 20, 30]);
        fs::write(root.join("a/one.png"), &png).unwrap();
        fs::write(root.join("a/b/two.png"), &png).unwrap();
        fs::write(root.join("a/b/notes.txt"), b"hello").unwrap();
        fs::write(root.join("a/.DS_Store"), b"junk").unwrap();
        let scan = scan_folder(root, &BTreeSet::new(), root, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(scan.media_files, 2);
        assert_eq!(scan.estimated_duplicates, 1);
        assert_eq!(scan.skipped_files, 1);
        assert_eq!(scan.folders.len(), 2);
        assert!(scan.issues.iter().any(|issue| issue.name.ends_with("notes.txt")));
    }
}
