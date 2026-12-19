//! Sidebar navigation keyboard focus helpers.

use super::*;

/// 侧栏导航蓝框只在键盘模态下显示：鼠标点击容器带来的聚焦不画框，
/// Tab / 方向键 / Enter 仍保留焦点与导航。
pub(crate) fn sidebar_focus_ring_visible(focused: bool, keyboard: bool) -> bool {
    focused && keyboard
}

impl AppView {
    pub(super) fn system_sidebar_rows(&self) -> &'static [(&'static str, IconName, NavSel)] {
        if self.space == AppSpace::Clips { &CLIPS_SYSTEM_NAVS } else { &GALLERY_SYSTEM_NAVS }
    }

    pub(crate) fn focus_sidebar_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_focus_index = self.system_sidebar_rows().iter()
            .position(|(_, _, nav)| *nav == self.navigation.nav).unwrap_or(0);
        self.sidebar_focus_scroll.set_offset(point(px(0.), px(0.)));
        self.sidebar_focus.focus(window, cx);
    }

    pub(crate) fn handle_sidebar_focus_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.system_sidebar_rows();
        let index = self.sidebar_focus_index.min(rows.len() - 1);
        match key {
            "up" => self.sidebar_focus_index = (index + rows.len() - 1) % rows.len(),
            "down" => self.sidebar_focus_index = (index + 1) % rows.len(),
            "enter" | "space" => {
                self.set_nav(rows[index].2.clone(), window, cx);
                self.sidebar_focus.focus(window, cx);
            }
            _ => return false,
        }
        self.sidebar_focus_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::sidebar_focus_ring_visible;

    #[::core::prelude::v1::test]
    fn sidebar_focus_ring_only_for_keyboard_modality() {
        assert!(sidebar_focus_ring_visible(true, true), "键盘导航聚焦显示蓝框");
        assert!(!sidebar_focus_ring_visible(true, false), "鼠标点侧栏不显示蓝框");
        assert!(!sidebar_focus_ring_visible(false, true));
        assert!(!sidebar_focus_ring_visible(false, false));
    }
}
