//! 右键菜单的子菜单栈与关闭收口。

use crate::*;

impl AppView {
    /// 打开主菜单内子菜单（当前菜单作为返回栈顶，Esc/左箭头逐层回退）。
    pub(crate) fn open_context_submenu(&mut self, menu: ContextMenu) {
        self.clear_inline_video_menu_bounds();
        self.navigation.context_menu_parent = self.navigation.context_menu.take();
        self.navigation.context_menu = Some(menu);
        self.navigation.context_menu_focus_restore = false;
    }

    /// 子菜单返回上一层；没有父菜单时返回 false（由调用方关闭菜单）。
    pub(crate) fn context_menu_back(&mut self) -> bool {
        if let Some(parent) = self.navigation.context_menu_parent.take() {
            self.clear_inline_video_menu_bounds();
            self.navigation.context_menu = Some(parent);
            true
        } else {
            false
        }
    }

    pub(crate) fn close_context_menu(&mut self) {
        let restore = self.navigation.context_menu.is_some() && !self.quiet_gallery_active();
        self.clear_inline_video_menu_bounds();
        self.navigation.context_menu = None;
        self.navigation.context_menu_parent = None;
        self.navigation.context_menu_focus_restore |= restore;
    }


    /// 回收站整仓数量：优先权威计数；计数尚未回包时按回收站当前条目兜底，避免入口闪没。
    pub(crate) fn trash_total(&self) -> usize {
        let counted = self.collection.counts.trashed;
        if counted > 0 {
            counted
        } else if self.navigation.nav == NavSel::Trash {
            self.collection.items.len()
        } else {
            0
        }
    }
}
