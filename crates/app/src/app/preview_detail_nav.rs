//! 沉浸详情的有界相邻导航（主图库专用，QuickLook/外部沿用既有循环）。

use crate::*;

impl AppView {
    /// 详情模式的有界相邻目标：首尾禁用、不循环；QuickLook 仍沿用既有循环切图。
    pub(crate) fn preview_neighbor_index(&self, delta: isize) -> Option<usize> {
        let len = self.preview_len();
        if len <= 1 {
            return None;
        }
        let current = self
            .modal
            .overlay
            .as_ref()
            .map(|ov| ov.index)
            .unwrap_or(0)
            .min(len - 1);
        if self.preview_source() == PreviewSource::Quiet {
            let next = current as isize + delta;
            return (0 <= next && (next as usize) < len).then_some(next as usize);
        }
        let mut candidate = current as isize;
        for _ in 0..len {
            candidate += delta;
            if candidate < 0 || candidate as usize >= len {
                return None;
            }
            if self
                .collection
                .items
                .get(candidate as usize)
                .is_some_and(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
            {
                return Some(candidate as usize);
            }
        }
        None
    }
}
