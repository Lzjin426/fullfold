//! 面向云同步与无锁定导出的共享清单原语。
//!
//! 唯一真相源：路径四类归属（`Truth / Derived / LocalState / Secret`）、确定性排序、
//! 流式完整 SHA-256 与排除名单都在这里定义；整库导出与未来的云同步共用同一套规则，
//! 不在清单里硬编码 `gallery / clips` 分区。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

/// 整库无锁定导出包的清单 schema。
pub const EXPORT_SCHEMA: &str = "fullfold-export/1";
/// 导出包内清单文件名。
pub const MANIFEST_FILE_NAME: &str = "manifest.json";
/// 导出包内校验和文件名。
pub const CHECKSUMS_FILE_NAME: &str = "checksums.sha256";
/// 流式读写默认缓冲（2 MiB，处于约定的 1–4 MiB 区间内）。
pub const STREAM_BUFFER_BYTES: usize = 2 * 1024 * 1024;

/// 路径在同步 / 导出体系中的四类归属。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathClass {
    /// 内容事实：条目 `item.json`、原件、文章正文/快照/配图、库元数据与导出可读层。
    Truth,
    /// 派生缓存：SQLite 索引、缩略图与其它可由真相源重建的文件。
    Derived,
    /// 设备本地状态：暂存目录、锁文件、下载哨兵等仅属于本机运行期的文件。
    LocalState,
    /// 敏感凭据：本地桥配对文件 `bridge.json` 等密钥，禁止进入任何导出或同步包。
    Secret,
}

impl PathClass {
    /// 稳定的 JSON / 清单字符串名。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Truth => "truth",
            Self::Derived => "derived",
            Self::LocalState => "local_state",
            Self::Secret => "secret",
        }
    }
}

/// 一条被清单收录的文件记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncEntry {
    /// 相对扫描根或导出根的 `/` 分隔路径。
    pub path: String,
    /// 路径四类归属。
    pub class: PathClass,
    /// 文件字节数。
    pub bytes: u64,
    /// 完整文件内容的 SHA-256（小写十六进制）。
    pub sha256: String,
}

impl SyncEntry {
    /// 标准 `sha256sum` 兼容行：`<sha256>  <path>`。
    pub fn checksum_line(&self) -> String {
        format!("{}  {}\n", self.sha256, self.path)
    }
}

/// 校验和回读核验结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerifyReport {
    /// 实际核验的清单条目数。
    pub checked: usize,
    /// 内容哈希不匹配的相对路径。
    pub mismatches: Vec<String>,
    /// 清单列出但实际缺失的相对路径。
    pub missing: Vec<String>,
    /// 目录中存在但清单未列出的相对路径（`checksums.sha256` 自身除外）。
    pub unlisted: Vec<String>,
}

impl VerifyReport {
    /// 没有任何不匹配、缺失或未列出文件时为真。
    pub fn is_ok(&self) -> bool {
        self.mismatches.is_empty() && self.missing.is_empty() && self.unlisted.is_empty()
    }
}

/// 把相对路径归一为 `/` 分隔、无前导 `./` 的稳定形式。
pub fn normalize_rel_path(rel: &str) -> String {
    let replaced = rel.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in replaced.split('/') {
        match part {
            "" | "." => {}
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// 判断相对路径是否在同步 / 导出排除名单内。
///
/// 严格排除：`.fullfold/`（含 `.tuxia/`）、`bridge.json`、`index.db*`（含锁）、
/// 缩略图/缓存目录、下载锁、暂存目录、系统垃圾文件与下载临时残片。
pub fn is_excluded_path(rel: &str) -> bool {
    let norm = normalize_rel_path(rel);
    if norm.is_empty() {
        return false;
    }
    let parts: Vec<&str> = norm.split('/').collect();
    if parts
        .iter()
        .any(|part| *part == ".fullfold" || *part == ".tuxia")
    {
        return true;
    }
    let file = parts.last().copied().unwrap_or_default();
    let lower = file.to_ascii_lowercase();
    if lower == "bridge.json"
        || lower == "index.db"
        || lower.starts_with("index.db-")
        || lower == ".download.lock"
    {
        return true;
    }
    if matches!(
        lower.as_str(),
        ".ds_store" | "thumbs.db" | "desktop.ini"
    ) {
        return true;
    }
    if lower.ends_with(".tmp") || lower.ends_with(".part") || lower.ends_with(".ytdl") {
        return true;
    }
    let first = parts.first().copied().unwrap_or_default();
    if first == "cache" || first == "staging" || first == "thumbs" {
        return true;
    }
    // `cache/thumbs/**` 与任意 `<...>/cache/thumbs/**` 属缩略图缓存。
    for pair in parts.windows(2) {
        if pair[0] == "cache" && pair[1] == "thumbs" {
            return true;
        }
    }
    false
}

/// 对相对路径做四类归属分类（先于排除判断，便于清单/测试直接审查任意路径）。
pub fn classify_path(rel: &str) -> PathClass {
    let norm = normalize_rel_path(rel);
    let parts: Vec<&str> = norm.split('/').filter(|part| !part.is_empty()).collect();
    if parts.is_empty() {
        return PathClass::Truth;
    }
    let file = parts.last().copied().unwrap_or_default();
    let lower = file.to_ascii_lowercase();
    let in_meta = parts
        .iter()
        .any(|part| *part == ".fullfold" || *part == ".tuxia");
    if lower == "bridge.json"
        || (in_meta && (lower.starts_with("token") || lower.ends_with(".token")))
    {
        return PathClass::Secret;
    }
    if in_meta {
        if lower == "library.json" || lower == "external-tags.json" {
            return PathClass::Truth;
        }
        if lower == "index.db" || lower.starts_with("index.db-") {
            return if lower.ends_with(".lock") {
                PathClass::LocalState
            } else {
                PathClass::Derived
            };
        }
        if parts.contains(&"cache") {
            return PathClass::Derived;
        }
        if parts.contains(&"staging")
            || parts.contains(&"tmp")
            || lower.ends_with(".lock")
            || lower == ".download.lock"
        {
            return PathClass::LocalState;
        }
        return PathClass::Truth;
    }
    if lower == "index.db" || lower.starts_with("index.db-") {
        return if lower.ends_with(".lock") {
            PathClass::LocalState
        } else {
            PathClass::Derived
        };
    }
    if lower == ".download.lock" || lower.ends_with(".lock") {
        return PathClass::LocalState;
    }
    let first = parts.first().copied().unwrap_or_default();
    if first == "cache" || first == "thumbs" {
        return PathClass::Derived;
    }
    if parts
        .windows(2)
        .any(|pair| pair[0] == "cache" && pair[1] == "thumbs")
    {
        return PathClass::Derived;
    }
    if first == "staging" {
        return PathClass::LocalState;
    }
    if lower.ends_with(".tmp") || lower.ends_with(".part") || lower.ends_with(".ytdl") {
        return PathClass::Derived;
    }
    PathClass::Truth
}

/// 流式计算文件 SHA-256 与字节数（不把整文件读入内存）。
///
/// `buffer_bytes` 限定在 64 KiB–4 MiB；传入 0 使用 [`STREAM_BUFFER_BYTES`]。
pub fn sha256_file_streaming(path: &Path, buffer_bytes: usize) -> io::Result<(u64, String)> {
    let size = if buffer_bytes == 0 {
        STREAM_BUFFER_BYTES
    } else {
        buffer_bytes.clamp(64 * 1024, 4 * 1024 * 1024)
    };
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; size];
    let mut bytes = 0u64;
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        bytes += read as u64;
    }
    Ok((bytes, hex_lower(hasher.finalize().as_slice())))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

fn sha256_file_streaming_cancellable(
    path: &Path,
    buffer_bytes: usize,
    cancel: Option<&AtomicBool>,
) -> io::Result<(u64, String)> {
    let size = if buffer_bytes == 0 {
        STREAM_BUFFER_BYTES
    } else {
        buffer_bytes.clamp(64 * 1024, 4 * 1024 * 1024)
    };
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; size];
    let mut bytes = 0u64;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
        }
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        bytes += read as u64;
    }
    Ok((bytes, hex_lower(hasher.finalize().as_slice())))
}

/// 扫描目录生成确定性排序的清单条目：跳过排除名单、符号链接与非普通文件。
pub fn scan_tree(root: &Path) -> io::Result<Vec<SyncEntry>> {
    scan_tree_inner(root, None)
}

/// 可取消版本的 [`scan_tree`]：取消时返回 `ErrorKind::Interrupted`。
pub fn scan_tree_cancellable(root: &Path, cancel: &AtomicBool) -> io::Result<Vec<SyncEntry>> {
    scan_tree_inner(root, Some(cancel))
}

fn scan_tree_inner(root: &Path, cancel: Option<&AtomicBool>) -> io::Result<Vec<SyncEntry>> {
    let mut entries = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
    {
        let entry = entry.map_err(|error| {
            io::Error::new(
                error
                    .io_error()
                    .map(io::Error::kind)
                    .unwrap_or(io::ErrorKind::Other),
                error.to_string(),
            )
        })?;
        let file_type = entry.file_type();
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = normalize_rel_path(&rel.to_string_lossy());
        if rel.is_empty() || is_excluded_path(&rel) {
            continue;
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
        }
        let (bytes, sha256) = sha256_file_streaming_cancellable(
            entry.path(),
            STREAM_BUFFER_BYTES,
            cancel,
        )?;
        entries.push(SyncEntry {
            class: classify_path(&rel),
            path: rel,
            bytes,
            sha256,
        });
    }
    sort_entries(&mut entries);
    Ok(entries)
}

/// 按相对路径做确定性字典序排序。
pub fn sort_entries(entries: &mut [SyncEntry]) {
    entries.sort_by(|a, b| a.path.cmp(&b.path));
}

/// 生成标准 `sha256sum` 兼容的校验和文本（按路径确定性排序）。
pub fn checksums_text(entries: &[SyncEntry]) -> String {
    let mut sorted: Vec<&SyncEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut out = String::with_capacity(sorted.len() * 96);
    for entry in sorted {
        out.push_str(&entry.checksum_line());
    }
    out
}

/// 按同步清单分类统计各类条目数（供清单摘要展示，不改变清单内容）。
pub fn class_counts(entries: &[SyncEntry]) -> BTreeMap<&'static str, usize> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for class in [
        PathClass::Truth,
        PathClass::Derived,
        PathClass::LocalState,
        PathClass::Secret,
    ] {
        counts.insert(class.as_str(), 0);
    }
    for entry in entries {
        *counts.entry(entry.class.as_str()).or_insert(0) += 1;
    }
    counts
}

fn safe_rel_for_verify(rel: &str) -> Option<String> {
    let norm = normalize_rel_path(rel);
    if norm.is_empty() {
        return None;
    }
    let path = Path::new(&norm);
    if !path.is_relative() {
        return None;
    }
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            _ => return None,
        }
    }
    Some(norm)
}

/// 回读核验 `checksums.sha256` 文本：逐条流式核对哈希，并报告缺失与未列出文件。
pub fn verify_checksums(root: &Path, checksums: &str) -> Result<VerifyReport, String> {
    let mut listed: BTreeSet<String> = BTreeSet::new();
    let mut report = VerifyReport::default();
    for (index, raw) in checksums.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let Some((hash, rest)) = line.split_once(' ') else {
            return Err(format!("校验和第 {} 行缺少分隔空格", index + 1));
        };
        let hash = hash.trim().to_ascii_lowercase();
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("校验和第 {} 行哈希格式非法", index + 1));
        }
        let rel = rest.trim_start_matches(' ').trim_start_matches('*');
        let Some(rel) = safe_rel_for_verify(rel) else {
            return Err(format!("校验和第 {} 行路径非法", index + 1));
        };
        if !listed.insert(rel.clone()) {
            return Err(format!("校验和存在重复路径：{rel}"));
        }
        report.checked += 1;
        let target = root.join(&rel);
        if !target.is_file() {
            report.missing.push(rel);
            continue;
        }
        let (_, actual) = sha256_file_streaming(&target, STREAM_BUFFER_BYTES)
            .map_err(|error| format!("读取 {rel} 失败：{error}"))?;
        if actual != hash {
            report.mismatches.push(rel);
        }
    }
    let entries = scan_tree(root).map_err(|error| format!("扫描导出目录失败：{error}"))?;
    for entry in entries {
        if entry.path == CHECKSUMS_FILE_NAME {
            continue;
        }
        if !listed.contains(&entry.path) {
            report.unlisted.push(entry.path);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree_fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |rel: &str, bytes: &[u8]| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        };
        write("2026/2026-12/cap_a/item.json", b"{\"id\":\"cap_a\"}");
        write("2026/2026-12/cap_a/files/original.png", b"png-a");
        write("2026/2026-12/cap_a/files/.download.lock", b"token");
        write("2026/2026-12/cap_a/versions/001.md", b"# v");
        write(".fullfold/library.json", b"{}");
        write(".fullfold/bridge.json", b"{\"token\":\"secret\"}");
        write(".fullfold/index.db", b"db");
        write(".fullfold/index.db-wal", b"wal");
        write(".fullfold/cache/thumbs/v2-x.jpg", b"thumb");
        write(".fullfold/staging/cap_b/owner.lock", b"lock");
        write(".fullfold/external-tags.json", b"{}");
        write("cache/thumbs/x.jpg", b"thumb");
        write("staging/cap_c/item.json", b"{}");
        write("2026/2026-12/cap_a/files/pending.part", b"part");
        write(".DS_Store", b"junk");
        dir
    }

    #[test]
    fn classification_covers_four_classes() {
        assert_eq!(classify_path("2026/2026-12/cap_a/item.json"), PathClass::Truth);
        assert_eq!(classify_path(".fullfold/library.json"), PathClass::Truth);
        assert_eq!(classify_path(".fullfold/index.db-wal"), PathClass::Derived);
        assert_eq!(classify_path(".fullfold/cache/thumbs/a.jpg"), PathClass::Derived);
        assert_eq!(classify_path("cache/thumbs/a.jpg"), PathClass::Derived);
        assert_eq!(classify_path(".fullfold/staging/cap_a/item.json"), PathClass::LocalState);
        assert_eq!(classify_path("files/.download.lock"), PathClass::LocalState);
        assert_eq!(classify_path(".fullfold/index.db-library.lock"), PathClass::LocalState);
        assert_eq!(classify_path(".fullfold/bridge.json"), PathClass::Secret);
        assert_eq!(classify_path("nested/bridge.json"), PathClass::Secret);
        assert_eq!(classify_path("markdown/travel/note-id.md"), PathClass::Truth);
    }

    #[test]
    fn exclusions_cover_secrets_index_cache_locks_staging_and_junk() {
        for excluded in [
            ".fullfold/library.json",
            ".fullfold/bridge.json",
            "bridge.json",
            "index.db",
            "index.db-wal",
            ".fullfold/index.db-library.lock",
            "cache/thumbs/a.jpg",
            "staging/cap_a/item.json",
            "2026/2026-12/cap_a/files/.download.lock",
            "2026/2026-12/cap_a/files/x.part",
            ".DS_Store",
            "Thumbs.db",
            "desktop.ini",
        ] {
            assert!(is_excluded_path(excluded), "{excluded} 应被排除");
        }
        for included in [
            "2026/2026-12/cap_a/item.json",
            "2026/2026-12/cap_a/files/original.jpg",
            "2026/2026-12/cap_a/versions/001.md",
            "markdown/旅行/照片-abcdef12.md",
            "manifest.json",
            "checksums.sha256",
            "README.md",
        ] {
            assert!(!is_excluded_path(included), "{included} 不应被排除");
        }
    }

    #[test]
    fn scan_tree_excludes_private_and_derived_paths_and_sorts_deterministically() {
        let dir = tree_fixture();
        let entries = scan_tree(dir.path()).unwrap();
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "2026/2026-12/cap_a/files/original.png",
                "2026/2026-12/cap_a/item.json",
                "2026/2026-12/cap_a/versions/001.md",
            ]
        );
        for entry in &entries {
            assert_eq!(entry.class, PathClass::Truth);
            assert_eq!(entry.sha256.len(), 64);
            assert!(entry.bytes > 0);
        }
        let again = scan_tree(dir.path()).unwrap();
        assert_eq!(entries, again);
        // 流式哈希与整段 SHA-256 一致。
        let expected = hex_lower(Sha256::digest(b"png-a").as_slice());
        let original = entries
            .iter()
            .find(|entry| entry.path.ends_with("original.png"))
            .unwrap();
        assert_eq!(original.sha256, expected);
        assert_eq!(original.bytes, 5);
    }

    #[test]
    fn checksums_roundtrip_and_detect_tamper_missing_and_unlisted() {
        let dir = tree_fixture();
        let mut entries = scan_tree(dir.path()).unwrap();
        // 再附加 manifest.json 模拟导出包最终状态。
        let path = dir.path().join("manifest.json");
        std::fs::write(&path, b"{\"export_complete\":true}").unwrap();
        let (bytes, sha256) = sha256_file_streaming(&path, STREAM_BUFFER_BYTES).unwrap();
        entries.push(SyncEntry {
            path: "manifest.json".to_string(),
            class: PathClass::Truth,
            bytes,
            sha256,
        });
        let text = checksums_text(&entries);
        let checksum_path = dir.path().join(CHECKSUMS_FILE_NAME);
        std::fs::write(&checksum_path, &text).unwrap();
        let report = verify_checksums(dir.path(), &text).unwrap();
        assert!(report.is_ok(), "初始核验应通过：{report:?}");
        assert_eq!(report.checked, entries.len());

        // 篡改一个文件 → mismatch；删除一个文件 → missing；新增一个文件 → unlisted。
        std::fs::write(dir.path().join("2026/2026-12/cap_a/item.json"), b"tampered").unwrap();
        std::fs::remove_file(dir.path().join("2026/2026-12/cap_a/versions/001.md")).unwrap();
        std::fs::write(dir.path().join("extra.txt"), b"unexpected").unwrap();
        let report = verify_checksums(dir.path(), &text).unwrap();
        assert!(!report.is_ok());
        assert!(report.mismatches.contains(&"2026/2026-12/cap_a/item.json".to_string()));
        assert!(report.missing.contains(&"2026/2026-12/cap_a/versions/001.md".to_string()));
        assert!(report.unlisted.contains(&"extra.txt".to_string()));
    }

    #[test]
    fn scan_tree_skips_symlinks_and_does_not_follow_them() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let dir = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            std::fs::write(outside.path().join("secret.txt"), b"secret").unwrap();
            std::fs::create_dir_all(dir.path().join("real")).unwrap();
            std::fs::write(dir.path().join("real/keep.txt"), b"keep").unwrap();
            symlink(outside.path(), dir.path().join("linkdir")).unwrap();
            symlink(outside.path().join("secret.txt"), dir.path().join("link.txt")).unwrap();
            let entries = scan_tree(dir.path()).unwrap();
            let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
            assert_eq!(paths, vec!["real/keep.txt"]);
        }
    }
}
