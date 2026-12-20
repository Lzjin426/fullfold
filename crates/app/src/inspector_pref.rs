//! 「检查器一键开关 + 两个空间各自记住偏好」的纯状态机。
//!
//! 规则（方案 A）：
//! - 图库空间：检查器默认展开；用户开/关后写入设置，跨启动记住；
//! - 剪藏空间：默认收起，但开关与图库一样落盘，重启 / 切空间后保持；
//! - 切空间只改变当前显示，不写偏好；只有用户在界面上显式操作才可能改偏好。
//!
//! 界面层只负责把 [`InspectorState::target_width`] 交给 `Spring` 做动画，
//! 状态判断都收敛在这里，便于单测。

use crate::AppSpace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InspectorState {
    /// 图库空间持久化的偏好：true = 展开。
    gallery_open: bool,
    /// 剪藏空间持久化的偏好：true = 展开（默认收起）。
    clips_open: bool,
    /// 当前是否收起（两个空间共用）。
    collapsed: bool,
    width: u32,
}

impl InspectorState {
    /// 启动时按初始空间构造：两个空间分别读取各自偏好。
    pub fn for_space(gallery_open: bool, clips_open: bool, space: AppSpace) -> Self {
        let mut state = Self {
            gallery_open,
            clips_open,
            collapsed: false,
            width: fullfold_core::config::typography::INSPECTOR_WIDTH_DEFAULT,
        };
        state.apply_space(space);
        state
    }

    pub fn gallery_open(&self) -> bool {
        self.gallery_open
    }

    pub fn clips_open(&self) -> bool {
        self.clips_open
    }

    pub fn collapsed(&self) -> bool {
        self.collapsed
    }

    /// 展开时给 Spring 的目标宽度；收起为 0。
    pub fn target_width(&self) -> f32 {
        if self.collapsed {
            0.0
        } else {
            self.width as f32
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn set_width(&mut self, width: f32) {
        use fullfold_core::config::typography::{INSPECTOR_WIDTH_MAX, INSPECTOR_WIDTH_MIN};
        self.width = (width.round() as u32).clamp(INSPECTOR_WIDTH_MIN, INSPECTOR_WIDTH_MAX);
    }

    /// 切空间：回到该空间自己的偏好状态；不改偏好。
    pub fn switch_space(&mut self, space: AppSpace) {
        self.apply_space(space);
    }

    /// 用户显式开/关（右上角按钮、顶栏 × 按钮、Cmd/Ctrl+I 共用）。
    ///
    /// 返回偏好是否发生变化：为 true 时调用方需要持久化设置。
    pub fn toggle(&mut self, space: AppSpace) -> bool {
        self.set_open(space, self.collapsed)
    }

    /// 用户显式设为展开/收起，语义同 [`Self::toggle`]。
    pub fn set_open(&mut self, space: AppSpace, open: bool) -> bool {
        self.collapsed = !open;
        let pref = match space {
            AppSpace::Gallery => &mut self.gallery_open,
            AppSpace::Clips => &mut self.clips_open,
        };
        if *pref == open {
            return false;
        }
        *pref = open;
        true
    }

    /// 只改当前显示（截图 / 自动化摆位），不动偏好。
    pub fn force_open(&mut self, open: bool) {
        self.collapsed = !open;
    }

    fn apply_space(&mut self, space: AppSpace) {
        self.collapsed = match space {
            AppSpace::Gallery => !self.gallery_open,
            AppSpace::Clips => !self.clips_open,
        };
    }
}

/// 剪藏里「阅读栏在展示某篇文章、选中态却为空」时，是否要把选中补回那篇文章。
///
/// 只描述规则；真正写 `selection` 与触发 `load_selection` 由 `AppView` 完成。
/// 触发场景：列表刷新（clear-on-apply）后选中被刷掉、`Esc` 清过选区。
pub(crate) fn needs_reader_selection(
    space: AppSpace,
    selection_empty: bool,
    has_reader_article: bool,
) -> bool {
    space == AppSpace::Clips && selection_empty && has_reader_article
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 图库：偏好展开（默认）。
    #[test]
    fn inspector_width_survives_collapse_and_space_changes() {
        let mut state = gallery();
        state.set_width(351.);
        state.switch_space(AppSpace::Clips);
        assert_eq!(state.target_width(), 0.);
        state.switch_space(AppSpace::Gallery);
        assert_eq!(state.target_width(), 351.);
    }

    fn gallery() -> InspectorState {
        InspectorState::for_space(true, false, AppSpace::Gallery)
    }

    #[test]
    fn gallery_defaults_to_open() {
        let state = gallery();
        assert!(state.gallery_open());
        assert!(!state.collapsed());
        assert_eq!(state.target_width(), crate::INSPECTOR_W);
    }

    #[test]
    fn clips_defaults_to_collapsed() {
        let state = InspectorState::for_space(true, false, AppSpace::Clips);
        assert!(state.collapsed());
        assert_eq!(state.target_width(), 0.0);
        // 剪藏默认收起不改图库偏好。
        assert!(state.gallery_open());
        assert!(!state.clips_open());
    }

    #[test]
    fn switching_back_to_gallery_restores_open_preference() {
        let mut state = gallery();
        state.switch_space(AppSpace::Clips);
        assert!(state.collapsed());
        state.switch_space(AppSpace::Gallery);
        assert!(!state.collapsed());
        assert_eq!(state.target_width(), crate::INSPECTOR_W);
    }

    #[test]
    fn closed_gallery_stays_closed_after_space_round_trip() {
        let mut state = InspectorState::for_space(false, false, AppSpace::Gallery);
        assert!(state.collapsed());
        state.switch_space(AppSpace::Clips);
        state.switch_space(AppSpace::Gallery);
        assert!(state.collapsed(), "图库偏好收起时，切回来仍应收起");
        assert!(!state.gallery_open());
    }

    #[test]
    fn toggling_inside_clips_updates_clips_preference_only() {
        let mut state = InspectorState::for_space(true, false, AppSpace::Clips);
        assert!(state.collapsed());
        assert!(state.toggle(AppSpace::Clips), "剪藏展开应写自己的偏好");
        assert!(!state.collapsed());
        assert!(state.clips_open());
        assert!(state.gallery_open(), "剪藏开关不应影响图库偏好");
        // 再收起，也要写偏好。
        assert!(state.toggle(AppSpace::Clips));
        assert!(state.collapsed());
        assert!(!state.clips_open());
        assert!(state.gallery_open());
    }

    #[test]
    fn clips_preference_survives_restart_and_space_round_trip() {
        // 模拟「剪藏里展开过 → 落盘 → 重启后读回」。
        let mut state = InspectorState::for_space(false, true, AppSpace::Clips);
        assert!(!state.collapsed(), "重启后剪藏应按偏好保持展开");
        assert_eq!(state.target_width(), crate::INSPECTOR_W);
        // 切去图库再切回来，剪藏展开也仍然保持。
        state.switch_space(AppSpace::Gallery);
        assert!(state.collapsed(), "图库按自己的偏好（收起）显示");
        state.switch_space(AppSpace::Clips);
        assert!(!state.collapsed());
        assert!(state.clips_open());
        assert!(!state.gallery_open());
    }

    #[test]
    fn toggling_inside_gallery_updates_preference() {
        let mut state = gallery();
        assert!(state.toggle(AppSpace::Gallery), "图库关闭检查器应写偏好");
        assert!(state.collapsed());
        assert!(!state.gallery_open());
        assert!(state.toggle(AppSpace::Gallery), "图库再次展开也应写偏好");
        assert!(!state.collapsed());
        assert!(state.gallery_open());
    }

    #[test]
    fn set_open_reports_change_only_when_preference_differs() {
        let mut state = gallery();
        assert!(
            !state.set_open(AppSpace::Gallery, true),
            "已是展开，不应重复写"
        );
        assert!(state.set_open(AppSpace::Gallery, false));
        assert!(
            !state.set_open(AppSpace::Gallery, false),
            "重复收起不应再写"
        );
        assert!(state.set_open(AppSpace::Gallery, true));
        // 剪藏只写自己的偏好，不碰图库。
        assert!(state.set_open(AppSpace::Clips, true));
        assert!(!state.set_open(AppSpace::Clips, true), "重复展开不应再写");
        assert!(state.gallery_open());
        assert!(state.clips_open());
    }

    #[test]
    fn target_width_follows_collapsed() {
        let mut state = gallery();
        assert_eq!(state.target_width(), crate::INSPECTOR_W);
        state.toggle(AppSpace::Gallery);
        assert_eq!(state.target_width(), 0.0);
        state.toggle(AppSpace::Gallery);
        assert_eq!(state.target_width(), crate::INSPECTOR_W);
    }

    #[test]
    fn force_open_does_not_touch_preference() {
        let mut state = InspectorState::for_space(false, false, AppSpace::Gallery);
        state.force_open(true);
        assert!(!state.collapsed());
        assert!(!state.gallery_open(), "截图摆位不应改写用户偏好");
        state.force_open(false);
        assert!(state.collapsed());
    }

    #[test]
    fn clips_reader_selects_when_selection_was_lost() {
        assert!(needs_reader_selection(AppSpace::Clips, true, true));
    }

    #[test]
    fn reader_selection_not_needed_when_already_selected() {
        assert!(!needs_reader_selection(AppSpace::Clips, false, true));
    }

    #[test]
    fn reader_selection_not_needed_without_reader_article() {
        assert!(!needs_reader_selection(AppSpace::Clips, true, false));
    }

    #[test]
    fn gallery_never_falls_back_to_clip_reader() {
        assert!(!needs_reader_selection(AppSpace::Gallery, true, true));
    }
}
