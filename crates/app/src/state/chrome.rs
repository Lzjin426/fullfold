//! Main-window pane dimensions and inspector state.

use crate::*;

pub(crate) struct ChromeState {
    pub(crate) sidebar_w: f32,
    pub(crate) clip_feed_w: f32,
    pub(crate) pane_drag: Option<PaneDrag>,
    pub(crate) sidebar_spring: Spring,
    pub(crate) inspector_spring: Spring,
    pub(crate) sidebar_collapsed: bool,
    /// 检查器状态机：图库与剪藏各自记住展开/收起偏好。
    pub(crate) inspector_state: inspector_pref::InspectorState,
}

impl ChromeState {
    pub(crate) fn switch_space(&mut self, space: AppSpace, inspector_limit: f32) {
        self.inspector_state.switch_space(space);
        self.inspector_spring
            .snap(self.inspector_state.target_width().min(inspector_limit));
    }

    /// Restore the inspector target for the active space.
    pub(crate) fn reset_for_library(&mut self, space: AppSpace) {
        self.inspector_state.switch_space(space);
        self.inspector_spring
            .set(self.inspector_state.target_width());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn space_switch_uses_destination_inspector_width_before_first_layout() {
        let mut chrome = ChromeState {
            sidebar_w: SIDEBAR_W,
            clip_feed_w: CLIP_FEED_W,
            pane_drag: None,
            sidebar_spring: Spring::new(SIDEBAR_W),
            inspector_spring: Spring::new(0.0),
            sidebar_collapsed: false,
            inspector_state: inspector_pref::InspectorState::for_space(true, false, AppSpace::Clips),
        };
        chrome.inspector_state.set_width(290.0);

        chrome.switch_space(AppSpace::Gallery, 260.0);
        assert_eq!(chrome.inspector_spring.value, 260.0);
        assert_eq!(chrome.inspector_spring.target, 260.0);
        assert!(!chrome.inspector_spring.step(1.0 / 60.0));

        chrome.switch_space(AppSpace::Clips, 260.0);
        assert_eq!(chrome.inspector_spring.value, 0.0);
        assert!(chrome.inspector_state.gallery_open());
        assert!(!chrome.inspector_state.clips_open());
        assert_eq!(chrome.inspector_state.width(), 290);
    }
}
