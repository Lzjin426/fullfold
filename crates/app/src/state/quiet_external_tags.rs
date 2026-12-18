//! 外部 Folder 图片标签的界面状态与迟到结果隔离。

use std::path::{Path, PathBuf};

/// 外部图片标识：来源（外部文件夹路径哈希）+ 相对路径共同定位，跨文件夹不串图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExternalTagKey {
    pub(crate) source_id: String,
    pub(crate) rel: String,
}

/// 当前选中外部图片的标签视图；除 `Verified` 外绝不展示旧标签。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum ExternalTagView {
    #[default]
    Hidden,
    Loading,
    Untagged,
    Verified {
        tags: Vec<String>,
        sha256: String,
    },
    Replaced {
        sha256: String,
    },
}

impl ExternalTagView {
    /// 仅内容核对通过时返回可展示标签。
    pub(crate) fn visible_tags(&self) -> &[String] {
        match self {
            Self::Verified { tags, .. } => tags,
            _ => &[],
        }
    }

    /// 是否允许打开已有图库标签选择器（不可用/缺失/读取中不允许）。
    pub(crate) fn can_edit(&self) -> bool {
        matches!(self, Self::Untagged | Self::Verified { .. } | Self::Replaced { .. })
    }

    /// 受保护写入需要携带的内容摘要；`Untagged` 首次打标由核心按需校验目标图。
    pub(crate) fn expected_sha256(&self) -> Option<&str> {
        match self {
            Self::Verified { sha256, .. } | Self::Replaced { sha256 } => Some(sha256),
            _ => None,
        }
    }
}

/// Quiet 视图里的外部标签状态；切库 / 切仓 / 扫描变化 / 选区变化都会推进代次并清空。
#[derive(Default)]
pub(crate) struct QuietExternalTagsState {
    pub(crate) current_key: Option<ExternalTagKey>,
    pub(crate) current_repo_id: Option<String>,
    pub(crate) view: ExternalTagView,
    pub(crate) picker_open: bool,
    pub(crate) pending_edit: bool,
    pub(crate) generation: u64,
    /// 当前外部标签批次：批次号与所属库/图片/仓库绑定，回包必须逐项匹配。
    pub(crate) batch_id: u64,
    pub(crate) batch_library_root: Option<PathBuf>,
    pub(crate) batch_key: Option<ExternalTagKey>,
    pub(crate) batch_repo_id: Option<String>,
    pub(crate) batch_current: Option<(String, bool)>,
    /// 标签浮层多标签顺序写入队列（外部单图每次仅允许 1 个在飞写入）。
    pub(crate) edit_queue: std::collections::VecDeque<(String, bool)>,
    pub(crate) batch_succeeded: Vec<(String, bool)>,
    pub(crate) batch_is_undo: bool,
}

impl QuietExternalTagsState {
    /// 清空当前批次运行时队列与代次绑定（失败状态已移交持久重试队列时使用）。
    pub(crate) fn reset_batch_runtime(&mut self) {
        self.pending_edit = false;
        self.batch_id = 0;
        self.batch_library_root = None;
        self.batch_key = None;
        self.batch_repo_id = None;
        self.batch_current = None;
        self.edit_queue.clear();
        self.batch_succeeded.clear();
        self.batch_is_undo = false;
    }

    /// 清空当前选中态并推进代次（旧核对/写入回包全部作废）。
    pub(crate) fn clear(&mut self) {
        if self.current_key.is_some()
            || self.current_repo_id.is_some()
            || self.view != ExternalTagView::Hidden
            || self.picker_open
            || self.pending_edit
        {
            self.generation = self.generation.wrapping_add(1);
        }
        self.current_key = None;
        self.current_repo_id = None;
        self.view = ExternalTagView::Hidden;
        self.picker_open = false;
        self.reset_batch_runtime();
    }

    /// 切库 / 离开仓库：清空并推进代次。
    pub(crate) fn reset_for_library(&mut self) {
        self.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    /// 选中一张新的外部图片：登记新 key、进入 Loading 并返回本次核对代次。
    pub(crate) fn begin_resolve(&mut self, key: ExternalTagKey, repo_id: String) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.current_key = Some(key);
        self.current_repo_id = Some(repo_id);
        self.view = ExternalTagView::Loading;
        self.picker_open = false;
        self.reset_batch_runtime();
        self.generation
    }
}

/// 迟到的核对/写入回包是否仍属于当前库、当前授权来源、当前选中图片与当前代次。
pub(crate) struct ExternalTagReplyCheck<'a> {
    pub(crate) reply_generation: u64,
    pub(crate) state_generation: u64,
    pub(crate) reply_key: &'a ExternalTagKey,
    pub(crate) current_key: Option<&'a ExternalTagKey>,
    pub(crate) reply_repo_id: &'a str,
    pub(crate) active_repo_id: Option<&'a str>,
    pub(crate) active_is_folder: bool,
    pub(crate) active_source_id: Option<&'a str>,
    pub(crate) reply_library_root: &'a Path,
    pub(crate) current_library_root: Option<&'a Path>,
    pub(crate) selected_rel: Option<&'a str>,
}

/// 严格校验：代次、来源+相对路径、仓库类型、当前库、选中项任一不匹配即丢弃。
pub(crate) fn tag_reply_is_current(check: &ExternalTagReplyCheck<'_>) -> bool {
    check.active_is_folder
        && check.reply_generation == check.state_generation
        && check.current_key == Some(check.reply_key)
        && check.active_repo_id == Some(check.reply_repo_id)
        && check.active_source_id == Some(check.reply_key.source_id.as_str())
        && check.current_library_root == Some(check.reply_library_root)
        && check.selected_rel == Some(check.reply_key.rel.as_str())
}

#[cfg(test)]
#[path = "../../tests/unit/quiet_external_tags_tests.rs"]
mod tests;
