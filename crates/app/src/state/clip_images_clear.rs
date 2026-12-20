//! 清理派生缩略图缓存后，复位剪藏配图内存中的旧路径 / 失败态 / 在途登记与轮次。

use crate::state::clip_images::ClipImagesState;

impl ClipImagesState {
    /// 清理派生缩略图缓存后作废旧路径、失败 / 在途记录与迟到回包（保留目录条目与选择）。
    pub(crate) fn clear_thumb_cache(&mut self) {
        self.thumbs.clear();
        self.thumb_pending.clear();
        self.thumb_failed.clear();
        self.thumb_round = self.thumb_round.wrapping_add(1).max(1);
    }
}
