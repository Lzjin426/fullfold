//! 列表外入口跳转到剪藏时的统一 reveal（一次性滚动到目标并保持高亮）。
//!
//! 选择来源明确分成两类：
//! - 列表内点击 / 键盘方向键：走 `select_index` / `on_tile_mouse_down` 既有滚动，不产生 reveal；
//! - 搜索、扩展打开、配图出处、视频直达、独立阅读窗定位等列表外入口：调用
//!   `request_clip_reveal` 挂起一次性请求，等当前库/剪藏空间/查询/列表布局就绪后才消费。
//!
//! 生命周期约束：快速连续跳转只保留最新目标；换库、离开剪藏、筛选后目标消失直接作废；
//! 列表内选择、空白点击、用户手动滚动立即取消，绝不在后续帧把用户拉回目标。

use crate::state::collection::RevealOutcome;
use crate::*;

impl AppView {
    /// 列表外入口指定打开/选中某个剪藏：挂起一次性 reveal 请求。
    pub(crate) fn request_clip_reveal(&mut self, id: &str) {
        if id.trim().is_empty() {
            return;
        }
        let library_generation = self.library.library_generation;
        self.collection
            .request_reveal(id.to_string(), library_generation);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 列表内普通选择 / 用户手动滚动 / 空白点击：取消未落地的 reveal，不产生新请求。
    pub(crate) fn cancel_clip_reveal(&mut self) {
        if self.collection.pending_reveal.is_none() {
            return;
        }
        self.collection.cancel_reveal();
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 当前空间列表是否已落地本轮查询（旧列表/在途查询不算）。
    fn clip_reveal_list_settled(&self) -> bool {
        self.collection.applied_query_gen == self.query_gen
            && !self.collection.applied_query_key.is_empty()
            && self.collection.applied_query_key == self.collection.query_key
            && self.presentation.load_error.is_none()
    }

    /// 列表行模型是否与当前条目对齐，且本帧会真正渲染列表（非纯净专注模式/外部仓库）。
    fn clip_reveal_list_layout_ready(&self) -> bool {
        !self.quiet_gallery_active()
            && !self.clip_focus_mode
            && self.collection.content_w > 1.0
            && self.collection.items.len().checked_add(2) == Some(self.collection.rows.len())
    }

    /// 在内容区即将渲染虚拟列表前调用：就绪后把目标滚到视口中央（仅消费一次）。
    ///
    /// 使用 `ScrollStrategy::Center` 让跳转目标完整可见（避免停在浮动顶栏下方），
    /// 之后不再跟随帧或查询拉回；用户手动滚动/列表内选择已先行取消请求。
    pub(crate) fn sync_pending_clip_reveal(&mut self) {
        if self.collection.pending_reveal.is_none() {
            return;
        }
        let settled = self.clip_reveal_list_settled();
        let layout_ready = self.clip_reveal_list_layout_ready();
        let outcome = self.collection.resolve_reveal(
            self.library.library_generation,
            self.space,
            settled,
            layout_ready,
        );
        if let RevealOutcome::Reveal(ix) = outcome {
            // 剪藏行模型：第 0 行为顶部占位，条目 ix 在虚拟列表第 ix + 1 行。
            self.collection
                .list_handle
                .scroll_to_item(ix + 1, ScrollStrategy::Center);
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
        }
    }

    /// 列表外入口统一将剪藏目标带回当前可见列表并安排一次性 reveal：
    /// - 目标已在剪藏列表：直接挂起 reveal 并返回其下标（调用方保持原选中/打开逻辑）；
    /// - 目标被空间/筛选/搜索/导航隐藏：切回剪藏、清筛选/搜索/导航回全部、挂起按 id
    ///   打开并重查；查询落地后由 `pending_panel_open` 选中/打开，再由 reveal 滚到目标。
    pub(crate) fn locate_clip_target_or_query(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.space == AppSpace::Clips
            && let Some(ix) = self.collection.items.iter().position(|item| item.id == id)
        {
            // 新的外部跳转取代尚未落地的旧按 id 打开/揭示请求。
            self.navigation.pending_panel_open = None;
            self.request_clip_reveal(id);
            return Some(ix);
        }
        self.clear_filters_for_hit_jump();
        self.navigation.nav = NavSel::All;
        self.apply_inplace_search_text("", window, cx);
        self.navigation.pending_panel_open = Some(id.to_string());
        if self.space != AppSpace::Clips {
            self.set_space(AppSpace::Clips, window, cx);
        } else {
            self.request_query(true);
        }
        self.request_clip_reveal(id);
        None
    }

    /// 列表外命中跳转前的统一筛选清理：退出配图视图、把会过滤目标的导航退回全部并清条件。
    pub(crate) fn clear_filters_for_hit_jump(&mut self) {
        self.leave_clip_images_view();
        if matches!(
            self.navigation.nav,
            NavSel::Unread
                | NavSel::Inbox
                | NavSel::Archived
                | NavSel::Highlighted
                | NavSel::Uncategorized
                | NavSel::Untagged
                | NavSel::Tag(_)
                | NavSel::Folder(_)
        ) {
            self.navigation.nav = NavSel::All;
        }
        self.navigation.conds.clear();
    }
}
