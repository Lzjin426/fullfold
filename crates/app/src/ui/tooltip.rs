//! 统一悬停提示气泡。
//!
//! 全软件所有轻量悬停说明（顶栏、侧栏顶/底、阅读器顶栏、底部浮岛、查找条）
//! 都经本模块构造：几何锚定在这里收口，绘制统一提升到 GPUI 的 deferred 根层。

use super::widgets::popup_shadow;
use crate::palette::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 悬停提示气泡统一走 GPUI 的 deferred 绘制层：延迟到整棵窗口树（侧栏 / 中栏 /
/// 阅读区 / 信息栏 / 各类横幅）全部绘制完之后再画，并且不受祖先 `overflow_hidden`
/// 裁切，因此不会再被任何相邻、下方或兄弟控件盖住。优先级高于 anchored 弹层
/// （priority 1/2），确保提示永远浮在最上层。
pub(crate) const HOVER_TIP_PRIORITY: usize = 100;

/// 悬停提示气泡相对按钮的锚定方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TipPlacement {
    /// 按钮下方、左缘对齐（顶栏左侧 / 侧栏顶部按钮）。
    BelowLeft,
    /// 按钮下方、右缘对齐（顶栏右侧按钮）。
    BelowRight,
    /// 按钮上方、左缘对齐（底栏左侧按钮，避免向下伸出窗口/被底边裁切）。
    AboveLeft,
    /// 按钮上方、右缘对齐（底栏右侧按钮）。
    AboveRight,
}

/// 锚定方向的两个正交维度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TipAnchor {
    pub above: bool,
    pub right_aligned: bool,
}

impl TipPlacement {
    pub(crate) fn anchor(self) -> TipAnchor {
        TipAnchor {
            above: matches!(self, Self::AboveLeft | Self::AboveRight),
            right_aligned: matches!(self, Self::BelowRight | Self::AboveRight),
        }
    }
}

/// 把提示气泡提升到 deferred 根绘制层（带最高优先级）。
pub(crate) fn hover_tip_layer(child: impl IntoElement) -> Deferred {
    deferred(child).with_priority(HOVER_TIP_PRIORITY)
}

/// 纯图标按钮的向下悬停提示气泡（图标按钮自身必须 `relative`）。
/// 只做「是什么 + 快捷键」，不承载动作；`shortcut` 为平台化组合键文案。
///
/// 气泡本体是 `deferred` 绘制：即便向下伸出顶栏带、落进横幅 / 搜索条 / 分段
/// 胶囊区域，也永远画在它们之上，且不被父容器 `overflow_hidden` 裁切。
pub(crate) fn icon_hover_tip(p: &Palette, label: &str, shortcut: Option<&str>) -> Deferred {
    icon_hover_tip_at(p, label, shortcut, TipPlacement::BelowLeft)
}

pub(crate) fn icon_hover_tip_right(
    p: &Palette,
    label: &str,
    shortcut: Option<&str>,
) -> Deferred {
    icon_hover_tip_at(p, label, shortcut, TipPlacement::BelowRight)
}

pub(crate) fn icon_hover_tip_at(
    p: &Palette,
    label: &str,
    shortcut: Option<&str>,
    placement: TipPlacement,
) -> Deferred {
    let anchor = placement.anchor();
    let mut tip = div()
        .absolute()
        .when(anchor.above, |d| d.bottom(px(32.)))
        .when(!anchor.above, |d| d.top(px(32.)))
        .when(anchor.right_aligned, |d| d.right(px(0.)))
        .when(!anchor.right_aligned, |d| d.left(px(-4.)))
        .occlude()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(6.))
        .bg(p.raised)
        .border_1()
        .border_color(p.border)
        .shadow(popup_shadow(p.is_dark))
        .whitespace_nowrap()
        .text_size(px(11.))
        .text_color(p.text_secondary)
        .child(label.to_string());
    if let Some(shortcut) = shortcut.filter(|s| !s.is_empty()) {
        tip = tip.child(
            div()
                .text_size(px(10.5))
                .text_color(p.text_tertiary)
                .child(shortcut.to_string()),
        );
    }
    hover_tip_layer(tip)
}

/// 悬停中的图标按钮补一个提示气泡；未悬停原样返回。
pub(crate) fn with_icon_tip(
    btn: Stateful<Div>,
    p: &Palette,
    hover: f32,
    placement: TipPlacement,
    label: &str,
    shortcut: Option<&str>,
) -> Stateful<Div> {
    if hover <= 0.001 {
        btn
    } else {
        btn.child(icon_hover_tip_at(p, label, shortcut, placement))
    }
}

#[cfg(test)]
mod tests {
    use super::{HOVER_TIP_PRIORITY, TipAnchor, TipPlacement};

    #[test]
    fn hover_tip_deferred_layer_outranks_popup_layers() {
        // anchored 弹层使用 priority 1/2；提示气泡必须更高，才能盖在任意浮层之上。
        assert!(
            HOVER_TIP_PRIORITY > 2,
            "悬停提示 deferred 优先级必须高于 anchored 弹层（当前 {HOVER_TIP_PRIORITY}）"
        );
    }

    #[test]
    fn tip_placement_anchors_cover_all_four_corners() {
        assert_eq!(
            TipPlacement::BelowLeft.anchor(),
            TipAnchor { above: false, right_aligned: false }
        );
        assert_eq!(
            TipPlacement::BelowRight.anchor(),
            TipAnchor { above: false, right_aligned: true }
        );
        assert_eq!(
            TipPlacement::AboveLeft.anchor(),
            TipAnchor { above: true, right_aligned: false }
        );
        assert_eq!(
            TipPlacement::AboveRight.anchor(),
            TipAnchor { above: true, right_aligned: true }
        );
    }
}
