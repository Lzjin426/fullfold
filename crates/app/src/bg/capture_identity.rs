//! 捕获与重抓操作的库身份、条目版本与请求号绑定。
//!
//! 后台任务是异步的：接收、弹确认、提交、完成四个阶段必须核对同一组标识，
//! 避免切库后旧库的回包弹出或写进新库，也避免旧完成回包误删新队列项。

use super::*;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_RECAPTURE_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

/// 由库 ID 与库根目录拼出稳定的图库身份串（ID 唯一，根目录防复制库同名）。
pub(crate) fn library_stamp_parts(library_id: &str, root: &std::path::Path) -> String {
    format!("{library_id}|{}", root.display())
}

/// 当前图库身份串；换库后必然变化。
pub(crate) fn library_stamp(info: &LibraryInfo) -> String {
    library_stamp_parts(&info.id, &info.root)
}

/// 后台当前已打开后端的图库身份串。
pub(crate) fn backend_library_stamp(backend: &SharedBackend) -> String {
    library_stamp(&backend.info())
}

/// 条目版本指纹：覆盖可被并发修改/删除的全部可观察字段。
pub(crate) fn item_version_token(item: &Item) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{item:?}").hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// 为一次重抓确认/提交生成进程内唯一请求号。
pub(crate) fn next_recapture_request_id() -> u64 {
    NEXT_RECAPTURE_REQUEST_ID.fetch_add(1, Ordering::Relaxed)
}
