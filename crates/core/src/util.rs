//! 内部工具：ID、时间、哈希、原子写盘。

use std::collections::hash_map::RandomState;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat, Utc};
use sha2::{Digest, Sha256};

use crate::api::{CoreError, Result};

const ULID_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
static ULID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 路径是否以 Windows 盘符开头（如 `C:` / `C:/` / `C:\`）。
///
/// Rust 的 `Path::components()` 只在 Windows 平台识别盘符；在 macOS/Linux 上
/// `C:/photos` 会被当成普通相对目录名，因此这里显式跨平台判断。
pub(crate) fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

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

pub use crate::meta_dir;

/// 新条目组装用的暂存目录名（位于元数据目录下）。
///
/// 不能叫 `tmp`：iCloud Drive 会按文件名把 `tmp` 目录排除出同步，此后把目录从这里
/// rename 进同步区会得到 `EDEADLK`（Resource deadlock avoided），导入全部失败。
pub(crate) const STAGING_DIR: &str = "staging";

/// 库的暂存目录：`<元数据目录>/staging`。
///
/// 维护打开会回收已放弃的暂存任务。
pub fn staging_dir(root: &Path) -> PathBuf {
    meta_dir(root).join(STAGING_DIR)
}

/// 旧版本使用的暂存目录名。
pub(crate) const LEGACY_TMP_DIR: &str = "tmp";

/// 打开固定锁文件并等待独占锁。关闭句柄时释放锁，锁文件本身长期保留。
pub(crate) fn lock_file(path: &Path) -> std::io::Result<File> {
    let file = File::options().write(true).create(true).truncate(false).open(path)?;
    loop {
        match file.lock() {
            Ok(()) => return Ok(file),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

/// 创建已配置平台默认标志的子进程命令：Windows 下自动 `CREATE_NO_WINDOW`，
/// 后台调用 yt-dlp / ffmpeg / tar 时不会弹出控制台黑窗。
pub(crate) fn child_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// 把整个目录从 `src` 移到 `dst`（`dst` 必须不存在）。
///
/// 优先 `rename`；在云同步目录（iCloud / Dropbox / OneDrive 等 File Provider）或跨卷时
/// `rename` 可能失败（`EDEADLK`、`EXDEV` 等），此时退回“递归复制 + 删除源目录”。
/// 复制中途失败会清掉半成品目标目录，源目录保留不动。
pub(crate) fn move_dir(src: &Path, dst: &Path) -> Result<()> {
    move_dir_with(src, dst, |from, to| fs::rename(from, to))
}

fn move_dir_with(
    src: &Path,
    dst: &Path,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
    let Err(rename_error) = rename(src, dst) else {
        return Ok(());
    };
    if dst.exists() {
        return Err(rename_error.into());
    }
    if let Err(copy_error) = copy_dir_all(src, dst) {
        let _ = fs::remove_dir_all(dst);
        return Err(copy_error.into());
    }
    let _ = fs::remove_dir_all(src);
    Ok(())
}

/// 递归复制目录，尽力保留文件修改时间。
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&from, &to)?;
            continue;
        }
        fs::copy(&from, &to)?;
        if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
            if let Ok(file) = File::options().write(true).open(&to) {
                let _ = file.set_modified(modified);
            }
        }
    }
    Ok(())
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

/// 流式计算文件 SHA-256 与字节数（只读打开；调用方按需限定只核对哪些文件）。
pub(crate) fn sha256_file(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut bytes = 0u64;
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        bytes += read as u64;
    }
    Ok((bytes, hex_lower(&hasher.finalize())))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_item(dir: &Path) {
        fs::create_dir_all(dir.join("files")).unwrap();
        fs::write(dir.join("files").join("original.png"), b"png-bytes").unwrap();
        fs::write(dir.join("item.json"), b"{}").unwrap();
    }

    fn deadlock(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::from_raw_os_error(11))
    }

    #[test]
    fn move_dir_renames_when_possible() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("staging").join("cap_1");
        let dst = tmp.path().join("2026").join("cap_1");
        make_item(&src);
        fs::create_dir_all(dst.parent().unwrap()).unwrap();

        move_dir(&src, &dst).unwrap();

        assert!(!src.exists());
        assert_eq!(
            fs::read(dst.join("files").join("original.png")).unwrap(),
            b"png-bytes"
        );
    }

    #[test]
    fn move_dir_falls_back_to_copy_when_rename_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("staging").join("cap_1");
        let dst = tmp.path().join("2026").join("cap_1");
        make_item(&src);
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        let mtime = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        File::options()
            .write(true)
            .open(src.join("files").join("original.png"))
            .unwrap()
            .set_modified(mtime)
            .unwrap();

        move_dir_with(&src, &dst, deadlock).unwrap();

        assert!(!src.exists(), "复制成功后应删除源目录");
        let original = dst.join("files").join("original.png");
        assert_eq!(fs::read(&original).unwrap(), b"png-bytes");
        assert_eq!(fs::read(dst.join("item.json")).unwrap(), b"{}");
        assert_eq!(fs::metadata(&original).unwrap().modified().unwrap(), mtime);
    }

    #[test]
    fn move_dir_does_not_touch_existing_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("staging").join("cap_1");
        let dst = tmp.path().join("2026").join("cap_1");
        make_item(&src);
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("keep.txt"), b"keep").unwrap();

        assert!(move_dir_with(&src, &dst, deadlock).is_err());

        assert!(src.join("item.json").is_file(), "失败时源目录保留");
        assert_eq!(fs::read(dst.join("keep.txt")).unwrap(), b"keep");
        assert!(!dst.join("item.json").exists());
    }
}
