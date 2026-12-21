//! 右键菜单在 devtools 状态快照里的稳定名字。

use super::*;

pub(super) fn context_menu_name(menu: &ContextMenu) -> &'static str {
    match &menu.kind {
        ContextMenuKind::Item(_) => "item",
        ContextMenuKind::ItemMore(_) => "item-more",
        ContextMenuKind::DetailMore => "detail-more",
        ContextMenuKind::Folder { .. } => "folder",
        ContextMenuKind::FolderMore { .. } => "folder-more",
        ContextMenuKind::Tag(_) => "tag",
        ContextMenuKind::TrashNav => "trash",
        ContextMenuKind::ToolbarTrash => "trash-more",
        ContextMenuKind::BatchMore => "selection-more",
        ContextMenuKind::ClipImageMore { .. } => "clip-image-more",
        ContextMenuKind::AppleMore => "apple-more",
        ContextMenuKind::QuietRepo { .. } => "quiet-repo",
        ContextMenuKind::QuietImage { .. } => "quiet-image",
        ContextMenuKind::QuietBatch { .. } => "quiet-batch",
        ContextMenuKind::AppleImage { .. } => "apple-image",
        ContextMenuKind::InlineVideo { .. } => "inline-video",
        ContextMenuKind::ReaderImageWidth { .. } => "reader-image-width",
        ContextMenuKind::MediaImageNote { .. } => "media-image-note",
    }
}
