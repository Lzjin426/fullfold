//! 统一小弹窗的场景枚举（与弹窗状态、渲染分离，便于独立演进）。

use crate::api::{FolderId, ItemId};
use super::models::PurgeSummary;

#[derive(Clone)]
pub(crate) enum DialogKind {
    NewFolder {
        parent: Option<FolderId>,
        parent_name: Option<String>,
    },
    ConfirmDeleteTag {
        name: String,
    },
    RenameFolder {
        id: FolderId,
        old_name: String,
    },
    ConfirmDeleteFolder {
        id: FolderId,
        name: String,
    },
    /// 批量删除前确认（≥5 项或含带批注的高亮）：确认后进回收站，仍可撤销。
    ConfirmTrash {
        ids: Vec<ItemId>,
        noted_highlights: bool,
    },
    ConfirmEmptyTrash {
        library_name: String,
        stamp: String,
        request_id: u64,
        snapshot: Option<std::sync::Arc<crate::api::TrashSnapshot>>,
    },
    ConfirmPurge {
        ids: Vec<ItemId>,
        summary: PurgeSummary,
    },
    /// 正文配图已在图库回收站：提示先恢复既有条目，确认后才恢复。
    AdoptRestoreImage {
        article_id: ItemId,
        dest: String,
        existing_id: ItemId,
    },
    /// 同库无法硬链接共用原图：提供可取消的独立「保存副本」。
    AdoptSaveCopy {
        article_id: ItemId,
        dest: String,
        reason: String,
    },
}
