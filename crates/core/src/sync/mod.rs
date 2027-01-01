//! 显式启用的本地优先同步核心与本地变更记录。
//!
//! - 只有在调用 [`Fullfold::sync_enable`] 后，核心写入口才开始记录变更；
//!   普通图库不生成任何同步文件，既有 `item.json` / `library.json` 格式不变。
//! - 设备状态只存于 `<meta>/sync/state.db`（SQLite 按条目 ID 持久化）；远端通过 [`SyncStorage`] 抽象访问，
//!   首个实现 [`LocalDirStorage`] 用本机临时目录模拟同一远端。
//! - 附件按 SHA-256 内容寻址、先完整上传再发布按设备递增的批次；
//!   每条变更带设备版本号与基线版本，支持离线标题/标签合并、同字段冲突保全
//!   双方可读内容、删改保稿与幂等重放。
//! - 快照/历史浏览只预留协议边界（[`ChangeBody`] 可独立扩展），不实现历史 UI 或自动清理。

mod catalog;
mod catalog_read;
mod catalog_write;
mod discovery;
mod engine;
mod hooks;
pub(crate) mod install;
mod lock;
mod merge;
mod merge_apply;
mod merge_common;
mod merge_plan;
mod merge_snapshot;
mod merge_stage;
mod merge_upload;
pub mod merge_join;
mod protocol;
mod purged;
pub mod s3;
mod state;
mod storage;
mod push_progress;
pub mod webdav;

pub use catalog::{
    CATALOG_PAGE_SIZE, CATALOG_RECENT_LIMIT, CatalogBlobRef, CatalogEntry, CatalogItem,
    CatalogRebuildReport, CatalogSlice,
};
pub(crate) use catalog::catalog_remote_counts;
pub use catalog_read::CatalogReader;
pub use engine::{PullReport, PushReport, SyncStatus};
pub use protocol::{
    AttachmentRef, ChangeBase, ChangeBody, ChangeFields, DeviceProgress, FieldChange,
    LibraryConfig, LibraryTagBase, MAX_ATTACHMENT_BYTES_PER_BATCH, MAX_ATTACHMENTS_PER_BATCH,
    MAX_CHANGES_PER_BATCH, MAX_PURGE_IDS, RemoteBatch, RemoteLibrary, SYNC_PROTOCOL,
    SYNC_PROTOCOL_LATEST, SYNC_PROTOCOL_V2, SyncChange, TitleValue,
    merge_deleted_conflict, merge_tags_conflict, merge_title_conflict, merge_title_values,
};
pub use s3::S3Storage;
pub use storage::{
    BoundedAttempt, BoundedObject, BoundedRead, ConditionalPut, LocalDirStorage, SyncStorage,
    VersionedBytes,
};
pub use webdav::WebDavStorage;
pub use crate::api::{
    CloudSyncCatalogProgress, CloudSyncProgress, CloudSyncPushPhase, CloudSyncPushProgress,
};
pub(crate) use push_progress::PushObserver;

// 供 crate 内其他模块使用（核心写入口记录钩子与脏 ID 恢复）。
pub(crate) use hooks::{
    enabled, mark_dirty_id, record_content_changed, record_created, record_library_change,
    record_updated, recover_dirty,
};
pub(crate) use install::open_existing_store;
pub(crate) use protocol::{
    apply_tag_delta, validate_attachment_path, validate_library_id, LIBRARY_ITEM_ID, PURGE_ITEM_ID,
};
pub(crate) use state::{TitleConflictCandidate, read_conflict_candidates};
