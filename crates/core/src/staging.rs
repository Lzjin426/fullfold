//! 暂存目录的生命周期。每个任务都有独立的文件锁租约。

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::api::Result;
use crate::util::{LEGACY_TMP_DIR, STAGING_DIR, lock_file, move_dir, now_ms};

const OWNER_FILE: &str = "owner.lock";
const LEGACY_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub(crate) struct StagedItem<'a> {
    meta: &'a Path,
    dir: PathBuf,
    payload: PathBuf,
    lease: Option<File>,
}

impl<'a> StagedItem<'a> {
    pub(crate) fn new(meta: &'a Path, id: &str, task: &str) -> Result<Self> {
        // 和回收方互斥，防止它看到已创建但尚未加锁的 owner 文件。
        let _gate = lock_file(&meta.join("staging.lock"))?;
        let dir = meta.join(STAGING_DIR).join(id);
        fs::create_dir(&dir)?;
        let mut item = Self {
            meta,
            payload: dir.join("item"),
            dir,
            lease: None,
        };
        let mut lease = File::create_new(item.dir.join(OWNER_FILE))?;
        lease.write_all(
            serde_json::json!({
                "pid": std::process::id(),
                "created_at_ms": now_ms(),
                "task": task,
            })
            .to_string()
            .as_bytes(),
        )?;
        lease.lock()?;
        item.lease = Some(lease);
        Ok(item)
    }

    pub(crate) fn payload(&self) -> &Path {
        &self.payload
    }

    pub(crate) fn publish(mut self, destination: &Path) -> Result<()> {
        // Windows 上先关闭租约句柄。提交期间仍由暂存总锁保护。
        let _gate = lock_file(&self.meta.join("staging.lock"))?;
        drop(self.lease.take());
        move_dir(&self.payload, destination)
    }
}

impl Drop for StagedItem<'_> {
    fn drop(&mut self) {
        // 关闭前清理载荷；关闭后回收方与这里都只可能清同一个已完成的任务。
        let _ = fs::remove_dir_all(&self.payload);
        drop(self.lease.take());
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(crate) fn recover(meta: &Path) -> Result<()> {
    let staging = meta.join(STAGING_DIR);
    fs::create_dir_all(&staging)?;
    let roots = [staging, meta.join(LEGACY_TMP_DIR)];
    if !roots
        .iter()
        .any(|dir| fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some()))
    {
        return Ok(());
    }
    let _gate = lock_file(&meta.join("staging.lock"))?;
    for dir in roots {
        if !fs::symlink_metadata(&dir).is_ok_and(|metadata| metadata.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && recoverable(&path) {
                let _ = fs::remove_dir_all(path);
            } else if kind.is_file() && legacy_is_stale(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }
    Ok(())
}

fn recoverable(dir: &Path) -> bool {
    let owner = dir.join(OWNER_FILE);
    match fs::symlink_metadata(&owner) {
        Ok(meta) if meta.is_file() => {
            // 租约只靠 OS 锁判活，耗时任务、系统休眠和 PID 复用都不会使它过期。
            File::options()
                .write(true)
                .open(owner)
                .is_ok_and(|file| file.try_lock().is_ok())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => legacy_is_stale(dir),
        _ => false,
    }
}

fn legacy_is_stale(path: &Path) -> bool {
    let old = |meta: &fs::Metadata| {
        meta.modified()
            .ok()
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|age| age >= LEGACY_MAX_AGE)
    };
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !old(&meta) {
        return false;
    }
    if meta.is_dir() {
        return walkdir::WalkDir::new(path)
            .min_depth(1)
            .into_iter()
            .all(|entry| {
                entry.is_ok_and(|entry| {
                    let kind = entry.file_type();
                    (kind.is_dir() || kind.is_file())
                        && entry.metadata().is_ok_and(|meta| old(&meta))
                })
            });
    }
    meta.is_file()
}
