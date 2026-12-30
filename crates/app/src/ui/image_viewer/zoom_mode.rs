//! 图片查看器缩放模式、倍率文案与纯倍率换算（与状态机分文件以守住体量红线）。

use super::state::{ViewerViewport, WHEEL_RATE};

/// 单次事件指数步进上限：极端脉冲不会一帧塌缩或暴涨，且永远为正不反转。
const MAX_STEP_EXP: f32 = 1.0;

/// 缩放模式：适应 / 原始大小 1:1 / 手动缩放；按用户选择判定选中态，不被相同百分比混淆。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ViewerZoomMode {
    #[default]
    Fit,
    Actual,
    Manual,
}

/// 缩放因子：对称指数 `exp(k * dy)`，上滚一格 + 下滚一格精确还原。
pub(crate) fn wheel_zoom_factor(dy_px: f32) -> f32 {
    wheel_zoom_factor_with_rate(dy_px, WHEEL_RATE)
}

pub(crate) fn wheel_zoom_factor_with_rate(dy_px: f32, rate: f32) -> f32 {
    if !dy_px.is_finite() || !rate.is_finite() {
        return 1.0;
    }
    let exponent = (rate * dy_px).clamp(-MAX_STEP_EXP, MAX_STEP_EXP);
    exponent.exp()
}

/// 触控板捏合倍率：Mac/Win 为比例差（0.1 = +10%），Linux 为线性差并温和钳制。
pub(crate) fn pinch_zoom_factor(delta: f32, is_linux: bool) -> f32 {
    if !delta.is_finite() {
        return 1.0;
    }
    let clamped = if is_linux {
        delta.clamp(-0.4, 0.4)
    } else {
        delta.clamp(-0.8, 0.8)
    };
    (1.0 + clamped).clamp(0.2, 5.0)
}

/// 缩放药丸文案：适应基准态显示「适应」，否则显示相对真实像素的百分比。
pub(crate) fn zoom_label(vp: &ViewerViewport, scale: f32) -> String {
    if vp.is_at_fit(scale) {
        crate::i18n::t("适应").to_string()
    } else {
        format!("{}%", (scale * 100.0).round().max(1.0) as u32)
    }
}
