//! Settings, shortcut, and window-bound state.

use crate::*;

pub(crate) struct WindowControlsState {
    /// 统一「设置」弹窗当前页签；`None` 表示关闭。
    pub(crate) settings_tab: Option<ui::settings_modal::SettingsTab>,
    /// 「扩展与高级」里「开发者与 AI 工具接入」折叠区是否展开（默认折叠）。
    pub(crate) settings_dev_tools_open: bool,
    /// 「?」键盘快捷键速查浮层是否打开。
    pub(crate) shortcuts_open: bool,
    /// 速查浮层的搜索词（实时过滤）。
    pub(crate) shortcut_query: String,
    /// 速查浮层搜索输入框。
    pub(crate) shortcut_search: Entity<InputState>,
    /// 上次落盘的窗口矩形；`bounds_pending` 是最近一次观察到、等待 2s 防抖写盘的矩形。
    /// 只记录「窗口态 + 可见」的窗口：最小化（Windows 会报 -32000）与最大化/全屏不覆盖。
    pub(crate) bounds_saved: Option<window_state::SavedBounds>,
    pub(crate) bounds_pending: Option<window_state::SavedBounds>,
    /// 是否已有一个 2s 防抖任务在等待（避免拖拽时为每次移动都起一个任务）。
    pub(crate) bounds_debounce_active: bool,
}

impl WindowControlsState {
    /// Settings, shortcut input, and saved window bounds survive library switches.
    pub(crate) fn reset_for_library(&mut self) {}
}
