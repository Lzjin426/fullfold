//! 内部工具：ID、时间、哈希、原子写盘。

use std::collections::hash_map::RandomState;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat, Utc};

use crate::api::{CoreError, Result};

const ULID_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
static ULID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 生成 26 位小写 ULID。
pub(crate) fn new_ulid() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let counter = ULID_COUNTER.fetch_add(1, Ordering::Relaxed);

    // 用两个随机种子的 SipHash 拼出 80 位随机段；同进程内计数器保证不重复。
    let mut h1 = RandomState::new().build_hasher();
    (ms, counter).hash(&mut h1);
    let r1 = h1.finish();
    let mut h2 = RandomState::new().build_hasher();
    (r1, counter, ms).hash(&mut h2);
    let r2 = h2.finish();

    let mut number = ((ms & ((1 << 48) - 1)) as u128) << 80;
    number |= (r1 as u128) << 16;
    number |= (r2 & 0xffff) as u128;

    let mut out = [0u8; 26];
    for slot in out.iter_mut().rev() {
        *slot = ULID_ALPHABET[(number & 31) as usize];
        number >>= 5;
    }
    String::from_utf8(out.to_vec()).expect("ULID 字母表为 ASCII")
}

/// 带前缀的新 ID：`cap_` / `fld_` / `lib_`。
pub(crate) fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", new_ulid())
}

/// unix 毫秒转 RFC3339（UTC，毫秒精度）。
pub(crate) fn ms_to_rfc3339(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).expect("epoch 有效"))
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// RFC3339 转 unix 毫秒；解析失败返回 `None`。
pub(crate) fn rfc3339_to_ms(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/// 当前 unix 毫秒。
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 解析库元数据目录：优先 `.fullfold`，若存在旧 `.tuxia` 则无缝向后兼容，新库默认 `.fullfold`。
pub fn meta_dir(root: &Path) -> PathBuf {
    let modern = root.join(".fullfold");
    if modern.exists() {
        return modern;
    }
    let legacy = root.join(".tuxia");
    if legacy.exists() {
        return legacy;
    }
    modern
}

/// 条目在库根下的规范目录：`<根>/YYYY/YYYY-MM/<id>`。
pub(crate) fn item_dir(root: &Path, added_ms: i64, id: &str) -> PathBuf {
    let dt = DateTime::<Utc>::from_timestamp_millis(added_ms)
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).expect("epoch 有效"));
    root.join(format!("{:04}", dt.format("%Y")))
        .join(format!("{}", dt.format("%Y-%m")))
        .join(id)
}

/// 小写十六进制。
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

/// 原子写文件：同目录临时文件 → 写入 → fsync → 改名覆盖。
///
/// 不允许调用方原地覆盖目标文件。Windows 上 `rename` 会替换已存在的目标。
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::Io(std::io::Error::other("目标路径没有父目录")))?;
    fs::create_dir_all(parent)?;

    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let tmp = parent.join(format!(".{filename}.{}.tmp", new_ulid()));

    let result = (|| -> Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        sync_dir(parent);
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 原子写 JSON（带换行，便于人工查看）。
pub(crate) fn atomic_write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| CoreError::Corrupt(format!("JSON 序列化失败：{e}")))?;
    bytes.push(b'\n');
    atomic_write(path, &bytes)
}

/// 尽力同步父目录，保证改名落盘；Windows 不支持对目录 fsync，忽略。
#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(file) = File::open(dir) {
        let _ = file.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

/// 文件修改时间，unix 毫秒；读不到时退回 0。
pub(crate) fn mtime_ms(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 规整标签：去空白、转小写、去空、去重并排序。
pub(crate) fn normalize_tags<I, S>(tags: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut set = std::collections::BTreeSet::new();
    for tag in tags {
        let tag = tag.as_ref().trim().to_lowercase();
        if !tag.is_empty() {
            set.insert(tag);
        }
    }
    set.into_iter().collect()
}
