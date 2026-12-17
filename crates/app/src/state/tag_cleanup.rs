//! 图库删标后的外部关联清理有效期（UI 侧）。
//!
//! 每条“主库已删、外部清理失败”的删除按 (库根, 归一化标签名) 只保留一个有效
//! `delete_id`：重建同名标签、再次删除同名、切换库、重复点击或旧回包晚到都必须
//! 失效，绝不能清新关联、移除新通知或提示错误成功。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) fn tag_cleanup_card_key(delete_id: u64) -> String {
    format!("tag-delete-partial:{delete_id}")
}

#[derive(Default)]
pub(crate) struct TagCleanupState {
    active: HashMap<(PathBuf, String), u64>,
}

impl TagCleanupState {
    /// 登记一次部分失败删除；若有被替代的旧删除，返回其 delete_id 供撤掉旧卡。
    pub(crate) fn register_partial(
        &mut self,
        library_root: &Path,
        name: &str,
        delete_id: u64,
    ) -> Option<u64> {
        let normalized = fullfold_core::normalize_tag_name(name)?;
        self.active
            .insert((library_root.to_path_buf(), normalized), delete_id)
    }

    pub(crate) fn is_current(&self, library_root: &Path, name: &str, delete_id: u64) -> bool {
        let Some(normalized) = fullfold_core::normalize_tag_name(name) else {
            return false;
        };
        self.active.get(&(library_root.to_path_buf(), normalized)) == Some(&delete_id)
    }

    /// 仅在仍是同一次有效删除时完结；重复/迟到/错库回包返回 false。
    pub(crate) fn complete_if_current(
        &mut self,
        library_root: &Path,
        name: &str,
        delete_id: u64,
    ) -> bool {
        let Some(normalized) = fullfold_core::normalize_tag_name(name) else {
            return false;
        };
        let key = (library_root.to_path_buf(), normalized);
        if self.active.get(&key) == Some(&delete_id) {
            self.active.remove(&key);
            true
        } else {
            false
        }
    }

    /// 重建同名标签或开始新的同名删除：撤销旧清理资格，返回旧 delete_id。
    pub(crate) fn cancel_for_tag(&mut self, library_root: &Path, name: &str) -> Option<u64> {
        let normalized = fullfold_core::normalize_tag_name(name)?;
        self.active.remove(&(library_root.to_path_buf(), normalized))
    }

    /// 切库：全部旧清理资格作废。
    pub(crate) fn clear(&mut self) {
        self.active.clear();
    }

    /// 回包必须同时属于当前库、当前有效删除、同一标准化标签与同一 delete_id。
    pub(crate) fn reply_is_current(
        &self,
        current_library_root: Option<&Path>,
        reply_library_root: &Path,
        name: &str,
        delete_id: u64,
    ) -> bool {
        current_library_root == Some(reply_library_root)
            && self.is_current(reply_library_root, name, delete_id)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tag_cleanup_state_tests.rs"]
mod tests;
