//! Sidebar navigation keyboard focus helpers.

use super::*;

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
