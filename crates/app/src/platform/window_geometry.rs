//! 主窗口与显示器之间的坐标换算。
//!
//! GPUI 的 macOS 窗口/显示器坐标都是「相对所在屏幕左上角」的局部坐标，
//! 而设置里的 `window_x/window_y` 与屏幕钳制需要全局逻辑坐标（Windows/Linux 本身就是全局坐标）。
//! 平台差异集中在这里，业务层只做加减法。

use gpui_kit::DisplayId;

/// 该显示器原点在全局逻辑坐标中的位置；非 macOS 与 GPUI 坐标一致，偏移为零。
pub(crate) fn display_origin(id: DisplayId) -> (f32, f32) {
    #[cfg(target_os = "macos")]
    {
        crate::platform::compare_window::screen_coordinates(id).1
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = id;
        (0.0, 0.0)
    }
}

/// 窗口当前所在显示器的全局原点；拿不到显示器时退回原点 `(0, 0)`。
pub(crate) fn window_display_origin(window: &gpui_kit::Window, cx: &gpui_kit::App) -> (f32, f32) {
    window
        .display(cx)
        .map(|display| display_origin(display.id()))
        .unwrap_or((0.0, 0.0))
}
