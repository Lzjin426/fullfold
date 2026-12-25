//! gpui-driver 测试构建专用的窗口渲染倍率开关（`FULLFOLD_DRIVER_SCALE`）。
//!
//! - 仅 `feature = "gpui-driver"` 下生效，正式版/默认构建完全不编入应用逻辑；解析函数保留
//!   单测入口。
//! - 不改系统显示设置、不写注册表、不进正式配置：只影响当前进程内的测试窗口。
//! - gpui 0.3 的 `Window::set_scale_factor` 在 `test-support` 下可用（`gpui-kit/driver`
//!   会开启 `test-support`），负责让 GPUI 的布局、字形与图元按指定倍率绘制。
//! - Windows 局限：仅调用 `set_scale_factor` 不会改变 HWND 交换链渲染目标的物理尺寸
//!   （平台层仍按显示器 DPI 创建 2040×1290 目标，1x 内容只画进左上角）。因此当倍率恰为
//!   `1.0` 时，在创建窗口前把当前线程切到 DPI unaware（`SetThreadDpiAwarenessContext`），
//!   让 GPUI 的平台层把本测试窗当作 1.0 倍屏（`GetDpiForWindow == 96`），随后把主窗客户区
//!   校正到目标逻辑尺寸，使物理像素、逻辑视口与渲染目标三者都是 1x。该上下文仅对本进程
//!   当前线程的新窗口生效，隐藏测试窗不呈现、不抢焦点；其它倍率在 Windows 上只做 GPUI
//!   内缩放（物理目标尺寸不变），不保证 1:1。

/// 指定测试窗口渲染倍率的环境变量。
#[cfg(feature = "gpui-driver")]
const SCALE_ENV: &str = "FULLFOLD_DRIVER_SCALE";
/// gpui-kit driver 自己的逻辑窗口尺寸环境变量（`WxH`）。
#[cfg(feature = "gpui-driver")]
const DRIVER_SIZE_ENV: &str = "GPUI_KIT_DRIVER_SIZE";

/// 解析倍率：必须是有限正数，非法值（空串、非数字、0、负数、NaN、无穷）一律忽略。
pub(crate) fn parse_scale(raw: Option<&str>) -> Option<f32> {
    let scale: f32 = raw?.trim().parse().ok()?;
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

#[cfg(feature = "gpui-driver")]
fn parse_driver_size(raw: Option<&str>) -> Option<(f32, f32)> {
    let (width, height) = raw?.trim().split_once(['x', 'X'])?;
    let width: f32 = width.trim().parse().ok()?;
    let height: f32 = height.trim().parse().ok()?;
    (width.is_finite() && height.is_finite() && width >= 1.0 && height >= 1.0)
        .then_some((width, height))
}

/// 窗口创建前调用：Windows 且请求倍率恰为 1.0 时，让当前线程的窗口按 1.0 倍屏创建。
#[cfg(feature = "gpui-driver")]
pub(crate) fn prepare_thread() {
    #[cfg(target_os = "windows")]
    if requested() == Some(1.0) {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_UNAWARE, SetThreadDpiAwarenessContext,
        };
        // 只改本线程后续窗口的 DPI 解释方式，不改系统设置；隐藏测试窗不呈现。
        let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE) };
    }
}

#[cfg(feature = "gpui-driver")]
fn requested() -> Option<f32> {
    parse_scale(std::env::var(SCALE_ENV).ok().as_deref())
}

/// 主窗口初始化时调用：按 `FULLFOLD_DRIVER_SCALE` 设定测试窗口渲染倍率。
#[cfg(feature = "gpui-driver")]
pub(crate) fn apply_to_window(
    window: &mut gpui_kit::Window,
    fallback: gpui_kit::Size<gpui_kit::Pixels>,
) {
    let Some(scale) = requested() else {
        return;
    };
    window.set_scale_factor(scale);
    // 进程已在 1.0 倍屏语义下：把窗口客户区校正到目标逻辑尺寸，使物理尺寸 == 逻辑尺寸。
    #[cfg(target_os = "windows")]
    if scale == 1.0 {
        let (width, height) = parse_driver_size(std::env::var(DRIVER_SIZE_ENV).ok().as_deref())
            .map(|(w, h)| (gpui_kit::px(w), gpui_kit::px(h)))
            .unwrap_or((fallback.width, fallback.height));
        window.resize(gpui_kit::size(width, height));
    }
    #[cfg(not(target_os = "windows"))]
    let _ = fallback;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_positive_finite_scales_only() {
        assert_eq!(parse_scale(Some("1.0")), Some(1.0));
        assert_eq!(parse_scale(Some(" 2 ")), Some(2.0));
        assert_eq!(parse_scale(Some("0.5")), Some(0.5));
        for invalid in [
            None,
            Some(""),
            Some("   "),
            Some("abc"),
            Some("0"),
            Some("-1"),
            Some("NaN"),
            Some("inf"),
        ] {
            assert_eq!(parse_scale(invalid), None, "{invalid:?}");
        }
    }
}
