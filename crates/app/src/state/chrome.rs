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
    /// Restore the inspector target for the active space.
    pub(crate) fn reset_for_library(&mut self, space: AppSpace) {
        self.inspector_state.switch_space(space);
        self.inspector_spring
            .set(self.inspector_state.target_width());
    }
}
