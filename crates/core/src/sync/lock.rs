//! 每图库单同步互斥：独立于图库写锁的跨进程文件锁，网络等待期间不阻塞本机剪藏/改名。
//!
//! 锁文件固定留在已启用图库的 `.fullfold/sync/sync.lock`，不删除、不抢删；
//! 进程退出或句柄关闭时由操作系统自动释放。未启用或只读图库在取锁前直接拒绝，
//! 不创建同步目录或任何锁文件。

use std::fs::File;

use crate::api::{CoreError, Result};
use crate::backend::Fullfold;
use crate::sync::state::SyncStore;

/// 持有期间独占该图库的同步操作；丢弃时关闭文件句柄并释放 OS 文件锁。
pub(crate) struct LibrarySyncLock {
    _file: File,
}

/// 取得该图库的同步互斥锁；同一图库的推送/拉取/重建目录串行，不同图库互不阻塞。
pub(crate) fn acquire_library_sync(ff: &Fullfold, action: &str) -> Result<LibrarySyncLock> {
    ff.ensure_writable()?;
    if !SyncStore::exists(ff.meta_path()) {
        return Err(CoreError::Unsupported(format!(
            "同步未显式启用，无法{action}：请先调用 sync_enable"
        )));
    }
    let path = ff.meta_path().join("sync").join("sync.lock");
    let file = crate::util::lock_file(&path)?;
    Ok(LibrarySyncLock { _file: file })
}
