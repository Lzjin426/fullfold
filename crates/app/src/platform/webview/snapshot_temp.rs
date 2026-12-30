//! 旧快照外开临时副本：始终创建脱敏副本，读取失败拒绝打开，副本在延迟/启动时清理。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SNAPSHOT_COPY_PREFIX: &str = "fullfold-snapshot-open-";
const LEGACY_SNAPSHOT_FILE_PREFIX: &str = "fullfold-snapshot-";
const CLEANUP_DELAY: Duration = Duration::from_secs(30);
const STALE_COPY_AGE: Duration = Duration::from_secs(10 * 60);

static COPY_COUNTER: AtomicU64 = AtomicU64::new(0);

fn now_epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0)
}

fn process_copy_stamp() -> u128 {
    static STAMP: OnceLock<u128> = OnceLock::new();
    *STAMP.get_or_init(now_epoch_ms)
}

fn process_copy_dir_name() -> String {
    format!(
        "{SNAPSHOT_COPY_PREFIX}{}-{}",
        std::process::id(),
        process_copy_stamp()
    )
}

fn process_copy_dir() -> PathBuf {
    std::env::temp_dir().join(process_copy_dir_name())
}

fn entry_is_older_than(path: &Path, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|elapsed| elapsed >= age)
}

fn copy_dir_timestamp(name: &str) -> Option<u128> {
    let rest = name.strip_prefix(SNAPSHOT_COPY_PREFIX)?;
    let (pid, stamp) = rest.rsplit_once('-')?;
    if pid.is_empty() || !pid.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    stamp.parse::<u128>().ok()
}

#[cfg(unix)]
fn create_private_copy_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn create_private_copy_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(unix)]
fn write_private_copy(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all().ok();
    Ok(())
}

#[cfg(not(unix))]
fn write_private_copy(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

fn remove_copy_entry(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// 启动/再次外开时回收超过年龄阈值且无活跃标记的其他进程副本，避免与并发实例互删
/// 刚创建但浏览器尚未读取的临时文件，同时防止崩溃残留 token 副本无限滞留。
pub(crate) fn cleanup_stale_snapshot_open_copies() {
    let current_name = process_copy_dir_name();
    let now_ms = now_epoch_ms();
    let stale_ms = STALE_COPY_AGE.as_millis();
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == current_name {
            continue;
        }
        if let Some(stamp_ms) = copy_dir_timestamp(&name) {
            if now_ms.saturating_sub(stamp_ms) < stale_ms {
                continue;
            }
            remove_copy_entry(&entry.path());
            continue;
        }
        if name.starts_with(SNAPSHOT_COPY_PREFIX)
            || (name.starts_with(LEGACY_SNAPSHOT_FILE_PREFIX) && name.ends_with(".html"))
        {
            if entry_is_older_than(&entry.path(), STALE_COPY_AGE) {
                remove_copy_entry(&entry.path());
            }
        }
    }
}

fn schedule_snapshot_copy_cleanup(path: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("fullfold-snapshot-clean".into())
        .spawn(move || {
            std::thread::sleep(CLEANUP_DELAY);
            let _ = std::fs::remove_file(&path);
            if let Some(parent) = path.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        });
}

/// 清理本进程已生成的全部快照临时副本（测试/退出回收入口）。
#[cfg(test)]
pub(crate) fn cleanup_snapshot_open_copies() {
    cleanup_stale_snapshot_open_copies();
    remove_copy_entry(&process_copy_dir());
}

/// 旧 snapshot.html 外开时始终写入脱敏临时副本（即使扫描器未发现可清洗内容也不直接
/// 打开原文件）；读取失败返回错误拒绝打开，绝不回退原路径。
pub(crate) fn sanitized_snapshot_open_path(path: &Path) -> Result<PathBuf, String> {
    if !crate::platform::webview::links::is_snapshot_html(path) {
        return Ok(path.to_path_buf());
    }
    cleanup_stale_snapshot_open_copies();
    let html = std::fs::read_to_string(path)
        .map_err(|err| format!("读取快照失败：{err}"))?;
    let cleaned = fullfold_core::sanitize_public_snapshot_html(&html);
    let dir = process_copy_dir();
    create_private_copy_dir(&dir).map_err(|err| format!("创建快照临时目录失败：{err}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let counter = COPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!("snapshot-{stamp}-{counter}.html"));
    if let Err(err) = write_private_copy(&temp, cleaned.as_bytes()) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("写入快照临时副本失败：{err}"));
    }
    schedule_snapshot_copy_cleanup(temp.clone());
    Ok(temp)
}
