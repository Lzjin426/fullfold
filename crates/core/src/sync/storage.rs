//! 最小对象存储接口与本地目录实现（用于本机临时目录模拟同一远端）。

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::api::{CoreError, Result};
use crate::util::{atomic_write, hex_lower};

pub(super) const PROBE_HTTP_TIMEOUT: Duration = Duration::from_secs(4);
pub(super) const PROBE_OBJECT_BYTES: usize = 16 * 1024;

pub(super) fn parse_retry_after(raw: &str) -> Option<Duration> {
    if let Ok(seconds) = raw.trim().parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let time = chrono::DateTime::parse_from_rfc2822(raw.trim()).ok()?;
    Some((time.with_timezone(&chrono::Utc) - chrono::Utc::now())
        .to_std()
        .unwrap_or_default())
}

/// 带版本戳的远端对象：`version` 为该对象当前内容的版本（本地为内容哈希，
/// WebDAV/S3 等真实存储可映射为 ETag 或条件写令牌）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionedBytes {
    /// 对象原始字节。
    pub bytes: Vec<u8>,
    /// 该次读取对应的版本戳。
    pub version: String,
}

/// 有界对象读取结果：超过允许字节数时只读入不超过上限的内容（或仅用元数据拒绝），
/// 不会把整份超大对象读进内存。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundedObject {
    /// 对象不存在。
    Missing,
    /// 对象完整读取且不超过上限。
    Found(Vec<u8>),
    /// 对象超过本次允许读取的字节上限；`bytes_read` 为实际读入/计入的字节数。
    TooLarge {
        /// 实际读入并计入预算的字节数（不超过本次上限）。
        bytes_read: u64,
    },
}

/// 成功响应正文的有界读取结果；`bytes_read` 不超过调用方给出的硬上限。
pub(super) struct BoundedHttpBody {
    pub(super) body: Vec<u8>,
    pub(super) overflow: bool,
    pub(super) bytes_read: u64,
}

/// 按内容长度与硬上限读取成功响应正文：不读取超过 `limit` 的字节。
///
/// - 声明长度已超过硬上限时直接返回超限，不读取正文；
/// - 否则最多读取 `limit` 字节；没有可信声明的 `Content-Length` 且恰好读满
///   `limit` 时保守判为超限，绝不再多读一个探测字节。
pub(super) fn read_bounded_http_body<R: Read>(
    reader: &mut R,
    limit: u64,
    content_length: Option<u64>,
) -> std::io::Result<BoundedHttpBody> {
    if content_length.is_some_and(|length| length > limit) {
        return Ok(BoundedHttpBody {
            body: Vec::new(),
            overflow: true,
            bytes_read: 0,
        });
    }
    let mut body = Vec::new();
    (&mut *reader).take(limit).read_to_end(&mut body)?;
    let bytes_read = body.len() as u64;
    let overflow = content_length != Some(bytes_read) && bytes_read == limit;
    Ok(BoundedHttpBody {
        body,
        overflow,
        bytes_read,
    })
}

/// 原子条件发布的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionalPut {
    /// 条件成立并完成原子写入。
    Written {
        /// 写入后的对象版本戳。
        version: String,
    },
    /// 当前版本与期望不一致，未写入任何字节。
    Conflict,
}

fn content_version(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

/// 同步远端的最小对象存储接口：整对象读写、前缀列举与清单原子条件发布。
///
/// 键使用 `/` 分隔的相对路径；实现必须原子写入完整对象，并拒绝非法键。
pub trait SyncStorage {
    /// 读取对象；不存在时返回 `Ok(None)`。
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>>;
    /// 有界读取对象：最多读入 `max_bytes` 字节，超过时返回 `BoundedObject::TooLarge`。
    ///
    /// 真实存储后端必须覆写此方法并保证成功响应与超限探测都不读取超过硬上限；
    /// 默认实现明确拒绝，禁止“先整包读取再截断记账”冒充有界读取。
    fn get_bounded(&self, key: &str, _max_bytes: u64) -> Result<BoundedObject> {
        Err(CoreError::Unsupported(format!(
            "存储后端未实现有界读取，拒绝整包读取：{key}"
        )))
    }
    /// 原子写入完整对象（覆盖同名对象）。
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()>;
    /// 列举所有以 `prefix` 开头的对象键，按字典序返回。
    fn list(&self, prefix: &str) -> Result<Vec<String>>;
    /// 一次读取对象字节与其当时的版本戳，供条件发布前比较。
    fn get_with_version(&self, key: &str) -> Result<Option<VersionedBytes>> {
        Ok(self.get(key)?.map(|bytes| {
            let version = content_version(&bytes);
            VersionedBytes { bytes, version }
        }))
    }
    /// 原子条件发布：仅当对象当前版本等于 `expected_version`（`None` 表示不存在）时写入；
    /// 条件不成立返回 [`ConditionalPut::Conflict`] 且不覆盖。不支持安全条件提交的实现
    /// 必须返回明确错误，禁止退化为先读再无条件覆盖。
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> Result<ConditionalPut> {
        let _ = (key, bytes, expected_version);
        Err(CoreError::Unsupported(format!(
            "当前存储不支持安全的原子条件发布，无法提交目录清单：{key}"
        )))
    }
}

struct CasLock {
    path: PathBuf,
}

impl CasLock {
    fn acquire(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let path = root.join(".fullfold-sync-catalog-cas.lock");
        for _ in 0..5_000 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    use std::io::Write;
                    let _ = writeln!(file, "catalog-cas");
                    let _ = file.sync_all();
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(error) => return Err(CoreError::Io(error)),
            }
        }
        Err(CoreError::Io(std::io::Error::other(
            "等待目录清单条件发布锁超时",
        )))
    }
}

impl Drop for CasLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// 本地目录实现：把同一目录当作远端根，原子写文件、目录即命名空间。
#[derive(Debug, Clone)]
pub struct LocalDirStorage {
    root: PathBuf,
}

impl LocalDirStorage {
    /// 以目录为远端根；目录可不存在，首次写入时创建。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 远端根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn resolve(&self, key: &str) -> Result<PathBuf> {
        validate_key(key)?;
        Ok(self.root.join(key))
    }
}

impl SyncStorage for LocalDirStorage {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let path = self.resolve(key)?;
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                Err(CoreError::Corrupt(format!("远端对象不能是符号链接：{key}")))
            }
            Ok(meta) if !meta.is_file() => {
                Err(CoreError::Corrupt(format!("远端对象不是普通文件：{key}")))
            }
            Ok(_) => fs::read(&path).map(Some).map_err(CoreError::Io),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(CoreError::Io(error)),
        }
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
        let path = self.resolve(key)?;
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                Err(CoreError::Corrupt(format!("远端对象不能是符号链接：{key}")))
            }
            Ok(meta) if !meta.is_file() => {
                Err(CoreError::Corrupt(format!("远端对象不是普通文件：{key}")))
            }
            Ok(meta) if meta.len() > max_bytes => Ok(BoundedObject::TooLarge { bytes_read: 0 }),
            Ok(_) => {
                let file = File::open(&path).map_err(CoreError::Io)?;
                let length = file.metadata().map_err(CoreError::Io)?.len();
                if length > max_bytes {
                    return Ok(BoundedObject::TooLarge { bytes_read: 0 });
                }
                let mut bytes = Vec::with_capacity(length as usize);
                let mut limited = file.take(max_bytes);
                limited.read_to_end(&mut bytes).map_err(CoreError::Io)?;
                let read = bytes.len() as u64;
                if read == max_bytes && length < max_bytes {
                    return Ok(BoundedObject::TooLarge { bytes_read: read });
                }
                Ok(BoundedObject::Found(bytes))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(BoundedObject::Missing)
            }
            Err(error) => Err(CoreError::Io(error)),
        }
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        let path = self.resolve(key)?;
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.file_type().is_symlink()
        {
            return Err(CoreError::Corrupt(format!("远端对象不能是符号链接：{key}")));
        }
        atomic_write(&path, bytes)
    }

    fn get_with_version(&self, key: &str) -> Result<Option<VersionedBytes>> {
        Ok(self.get(key)?.map(|bytes| {
            let version = content_version(&bytes);
            VersionedBytes { bytes, version }
        }))
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> Result<ConditionalPut> {
        validate_key(key)?;
        let _lock = CasLock::acquire(&self.root)?;
        let current = self.get(key)?;
        let current_version = current.as_ref().map(|current| content_version(current));
        let matches = match (expected_version, current_version.as_deref()) {
            (None, None) => true,
            (Some(expected), Some(current)) => expected == current,
            _ => false,
        };
        if !matches {
            return Ok(ConditionalPut::Conflict);
        }
        self.put(key, bytes)?;
        Ok(ConditionalPut::Written {
            version: content_version(bytes),
        })
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        validate_prefix(prefix)?;
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        // 只遍历前缀对应的子目录，不扫描整棵远端树（例如只列 devices/ 时
        // 绝不触碰 batches/ 与 attachments/）。
        let trimmed = prefix.trim_end_matches('/');
        let base_rel = if trimmed.is_empty() {
            ""
        } else {
            trimmed
                .rsplit_once('/')
                .map(|(parent, _)| parent)
                .unwrap_or(trimmed)
        };
        let base = if base_rel.is_empty() {
            self.root.clone()
        } else {
            self.root.join(base_rel)
        };
        if !base.exists() {
            return Ok(Vec::new());
        }
        let mut keys = Vec::new();
        for entry in WalkDir::new(&base)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
        {
            let entry = entry.map_err(|error| {
                CoreError::Io(std::io::Error::other(format!("列举远端对象失败：{error}")))
            })?;
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(&self.root) else {
                continue;
            };
            let key = rel.to_string_lossy().replace('\\', "/");
            if key.split('/').any(|part| part.starts_with('.')) || key.ends_with(".tmp") {
                continue;
            }
            validate_key(&key)?;
            if key.starts_with(prefix) {
                keys.push(key);
            }
        }
        keys.sort();
        Ok(keys)
    }
}

/// 校验存储键：只允许安全相对路径段，拒绝空段、`.`、`..`、反斜杠与绝对路径。
pub(crate) fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 512 || key.starts_with('/') || key.ends_with('/') {
        return Err(CoreError::Corrupt(format!("远端对象键非法：{key}")));
    }
    if key.contains('\\') || key.contains('\0') {
        return Err(CoreError::Corrupt(format!("远端对象键非法：{key}")));
    }
    for part in key.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(CoreError::Corrupt(format!("远端对象键越界：{key}")));
        }
        if !part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        {
            return Err(CoreError::Corrupt(format!("远端对象键含非法字符：{key}")));
        }
    }
    Ok(())
}

fn validate_prefix(prefix: &str) -> Result<()> {
    if prefix.is_empty() {
        return Ok(());
    }
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    validate_key(trimmed)?;
    if prefix.ends_with("//") {
        return Err(CoreError::Corrupt(format!("远端前缀非法：{prefix}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_reject_traversal_and_absolute_paths() {
        for good in ["library.json", "attachments/abc", "batches/dev_1/1.json"] {
            assert!(validate_key(good).is_ok(), "{good} 应合法");
        }
        for bad in [
            "",
            "../x",
            "a/../../x",
            "/etc/passwd",
            "a\\b",
            "a//b",
            "batches/dev 1/1.json",
        ] {
            assert!(validate_key(bad).is_err(), "{bad} 应被拒绝");
        }
    }

    #[test]
    fn local_dir_storage_roundtrip_and_prefix_list() {
        let dir = tempfile::tempdir().unwrap();
        let storage = LocalDirStorage::new(dir.path().join("remote"));
        assert_eq!(storage.get("library.json").unwrap(), None);
        assert!(storage.list("batches/").unwrap().is_empty());
        storage.put("library.json", b"{}").unwrap();
        storage.put("batches/dev_a/2.json", b"2").unwrap();
        storage.put("batches/dev_a/1.json", b"1").unwrap();
        assert_eq!(
            storage.get("batches/dev_a/1.json").unwrap(),
            Some(b"1".to_vec())
        );
        assert_eq!(
            storage.list("batches/").unwrap(),
            vec!["batches/dev_a/1.json", "batches/dev_a/2.json"]
        );
        assert!(storage.put("../escape", b"x").is_err());
        assert!(storage.get("batches/../escape").is_err());
    }

    #[test]
    fn conditional_put_is_atomic_across_storage_instances() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("remote");
        let first = LocalDirStorage::new(&root);
        let second = LocalDirStorage::new(&root);
        assert!(matches!(
            first
                .put_if_version("catalog/manifest.json", b"m0", None)
                .unwrap(),
            ConditionalPut::Written { .. }
        ));
        let version = first
            .get_with_version("catalog/manifest.json")
            .unwrap()
            .unwrap()
            .version;
        let barrier = std::sync::Barrier::new(2);
        let (left, right) = std::thread::scope(|scope| {
            let left = scope.spawn(|| {
                barrier.wait();
                first
                    .put_if_version("catalog/manifest.json", b"m1", Some(&version))
                    .unwrap()
            });
            let right = scope.spawn(|| {
                barrier.wait();
                second
                    .put_if_version("catalog/manifest.json", b"m2", Some(&version))
                    .unwrap()
            });
            (left.join().unwrap(), right.join().unwrap())
        });
        let written = [&left, &right]
            .iter()
            .filter(|outcome| matches!(outcome, ConditionalPut::Written { .. }))
            .count();
        let conflicted = [&left, &right]
            .iter()
            .filter(|outcome| matches!(outcome, ConditionalPut::Conflict))
            .count();
        assert_eq!(written, 1, "两个实例并发条件写只能有一个成功");
        assert_eq!(conflicted, 1);
        let current = second.get("catalog/manifest.json").unwrap().unwrap();
        assert!(current == b"m1" || current == b"m2");
        // 旧版本令牌已失效，不得覆盖当前内容。
        assert_eq!(
            second
                .put_if_version("catalog/manifest.json", b"stale", Some(&version))
                .unwrap(),
            ConditionalPut::Conflict
        );
        assert_eq!(
            second.get("catalog/manifest.json").unwrap().unwrap(),
            current
        );
    }

    #[test]
    fn bounded_http_body_never_reads_past_hard_limit() {
        struct CountingReader {
            data: Vec<u8>,
            pos: usize,
        }
        impl Read for CountingReader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let remaining = self.data.len().saturating_sub(self.pos);
                let take = remaining.min(buf.len());
                buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
                self.pos += take;
                Ok(take)
            }
        }
        let mut reader = CountingReader {
            data: b"0123456789".to_vec(),
            pos: 0,
        };
        let out = read_bounded_http_body(&mut reader, 4, None).unwrap();
        assert_eq!(reader.pos, 4, "无长度声明时最多读取硬上限字节，不再额外探测");
        assert!(out.overflow);
        assert_eq!(out.bytes_read, 4);

        let mut reader = CountingReader {
            data: b"0123456789".to_vec(),
            pos: 0,
        };
        let out = read_bounded_http_body(&mut reader, 4, Some(10)).unwrap();
        assert_eq!(reader.pos, 0, "声明长度超限时仅凭元数据拒绝，不读正文");
        assert!(out.overflow);
        assert_eq!(out.bytes_read, 0);

        let mut reader = CountingReader {
            data: b"0123".to_vec(),
            pos: 0,
        };
        let out = read_bounded_http_body(&mut reader, 4, Some(4)).unwrap();
        assert_eq!(reader.pos, 4);
        assert!(!out.overflow, "声明长度等于上限时可完整读取");
        assert_eq!(out.body, b"0123");
        assert_eq!(out.bytes_read, 4);
    }

    #[test]
    fn list_only_walks_prefix_subtree() {
        let dir = tempfile::tempdir().unwrap();
        let storage = LocalDirStorage::new(dir.path().join("remote"));
        storage.put("devices/dev_a/progress.json", b"{}").unwrap();
        // 在同级放一个目录名占位的坏文件，若 list("devices/") 全树扫描就会报错。
        std::fs::create_dir_all(dir.path().join("remote").join("batches")).unwrap();
        std::fs::create_dir_all(dir.path().join("remote").join("attachments")).unwrap();
        std::fs::write(
            dir.path().join("remote").join("batches").join("broken key"),
            b"x",
        )
        .unwrap();
        assert_eq!(
            storage.list("devices/").unwrap(),
            vec!["devices/dev_a/progress.json"]
        );
    }
}
