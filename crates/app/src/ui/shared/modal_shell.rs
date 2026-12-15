//! Shared full-window backdrop for modal and preview surfaces.

use gpui_kit::*;

/// Build the color layer; event handling remains with the owning surface.
pub(crate) fn backdrop(color: Hsla) -> Div {
    div().absolute().inset_0().bg(color)
}

/// Full-window hit target; callers attach their existing close and key handlers.
pub(crate) fn frame() -> Div {
    div().absolute().inset_0().occlude()
}

/// Center the dialog while keeping its own hit testing and appearance.
pub(crate) fn centered() -> Div {
    gpui_kit::component::v_flex()
        .relative()
        .size_full()
        .items_center()
        .justify_center()
}

/// 顶部固定锚点 + 水平居中：内容/标签切换时弹窗顶部与左右位置零跳变。
pub(crate) fn top_centered(top_px: f32) -> Div {
    gpui_kit::component::v_flex()
        .relative()
        .size_full()
        .items_center()
        .pt(px(top_px))
}


/// 统一模态遮罩强度：暗色更深、浅色更轻，所有小弹窗与选择器共用。
pub(crate) fn scrim_alpha(is_dark: bool) -> f32 {
    if is_dark { 0.46 } else { 0.24 }
}
