//! 旧快照外开临时副本：始终创建脱敏副本，读取失败拒绝打开，副本在延迟/启动时清理。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SNAPSHOT_COPY_PREFIX: &str = "fullfold-snapshot-open-";
const LEGACY_SNAPSHOT_FILE_PREFIX: &str = "fullfold-snapshot-";
const CLEANUP_DELAY: Duration = Duration::from_secs(30);

static COPY_COUNTER: AtomicU64 = AtomicU64::new(0);

fn process_copy_dir() -> PathBuf {
    std::env::temp_dir().join(format!("{SNAPSHOT_COPY_PREFIX}{}", std::process::id()))
}

fn remove_copy_entry(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// 启动/再次外开时回收其他进程遗留的旧式快照临时文件与目录，避免 token 副本滞留。
pub(crate) fn cleanup_stale_snapshot_open_copies() {
    let current_name = format!("{SNAPSHOT_COPY_PREFIX}{}", std::process::id());
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == current_name {
            continue;
        }
        if name.starts_with(SNAPSHOT_COPY_PREFIX)
            || (name.starts_with(LEGACY_SNAPSHOT_FILE_PREFIX) && name.ends_with(".html"))
        {
            remove_copy_entry(&entry.path());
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
    std::fs::create_dir_all(&dir).map_err(|err| format!("创建快照临时目录失败：{err}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let counter = COPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!("snapshot-{stamp}-{counter}.html"));
    if let Err(err) = std::fs::write(&temp, cleaned.as_bytes()) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("写入快照临时副本失败：{err}"));
    }
    schedule_snapshot_copy_cleanup(temp.clone());
    Ok(temp)
}
