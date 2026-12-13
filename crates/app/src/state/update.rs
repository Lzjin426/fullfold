//! Update and version-history state owned by the main window.

use crate::update;
use gpui_kit::ScrollHandle;

pub(crate) struct UpdateState {
    pub status: update::State,
    pub whats_new_open: bool,
    pub whats_new_scroll: ScrollHandle,
    pub whats_new_measured: bool,
    pub version_history_open: Option<&'static str>,
}

impl UpdateState {
    pub fn new(status: update::State) -> Self {
        Self {
            status,
            whats_new_open: false,
            whats_new_scroll: ScrollHandle::new(),
            whats_new_measured: false,
            version_history_open: None,
        }
    }

    /// Keep update status and reset the library-specific release-note card.
    pub(crate) fn reset_for_library(&mut self, show: bool) {
        self.whats_new_open = show;
        self.whats_new_measured = false;
        self.whats_new_scroll
            .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)));
    }
}
