//! 正文图片外圈四角折角手柄：几何、配色与方向符号（纯计算，不依赖界面状态）。

use gpui_kit::{rgb, CursorStyle, Hsla};
use crate::palette::alpha_mul;

/// 图片外圈四角 L 形折角手柄所在角。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl ImageCorner {
    /// 四角顺序：左上、右上、左下、右下。
    pub(crate) const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    pub(crate) fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    pub(crate) fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    /// 元素 id 用的稳定短名。
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::TopLeft => "tl",
            Self::TopRight => "tr",
            Self::BottomLeft => "bl",
            Self::BottomRight => "br",
        }
    }

    /// 方向符号：左上/右下走 `↖↘`（nwse），右上/左下走 `↗↙`（nesw）。
    pub(crate) fn direction_symbol(self) -> &'static str {
        match self {
            Self::TopLeft | Self::BottomRight => "↖↘",
            Self::TopRight | Self::BottomLeft => "↗↙",
        }
    }

    /// 对应斜向缩放光标。GPUI 的 `ResizeUpLeftDownRight` 映射 nwse，
    /// `ResizeUpRightDownLeft` 映射 nesw。
    pub(crate) fn cursor_style(self) -> CursorStyle {
        match self {
            Self::TopLeft | Self::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            Self::TopRight | Self::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
        }
    }
}

/// 折角描边粗细（px）。
pub(crate) const CORNER_STROKE: f32 = 2.0;
/// 折角描边距图片外缘的净空（px）：折角几何落在外扩 5–7px 处，绝不压住画面。
pub(crate) const CORNER_GAP: f32 = 5.0;
/// 折角手柄命中盒边长（px），完全位于图片外缘之外。
pub(crate) const CORNER_HANDLE_SIZE: f32 = 14.0;
/// 命中盒向图片外扩的偏移（px）：与边长相等，内沿贴合图片外缘，0px 压图。
pub(crate) const CORNER_HANDLE_OFFSET: f32 = CORNER_HANDLE_SIZE;
/// L 形折角短臂长度（px）：从净空 + 描边起算，完整落在命中盒内。
pub(crate) const CORNER_ARM: f32 = CORNER_GAP + CORNER_STROKE;
/// 图片舞台四周留白（px）：容纳外圈折角热区，命中盒外缘不越界。
pub(crate) const CORNER_STAGE_PAD: f32 = CORNER_HANDLE_OFFSET;

/// 折角 L 两条圆端短臂在手柄命中盒内的局部矩形 `(x, y, w, h)`。
/// 水平臂与竖直臂在外侧角点相接，形成紧贴图片角外的一对折角。
pub(crate) fn corner_bars(corner: ImageCorner) -> [(f32, f32, f32, f32); 2] {
    let outer = CORNER_HANDLE_SIZE - CORNER_GAP - CORNER_STROKE;
    let hx = if corner.is_left() { outer } else { 0.0 };
    let hy = if corner.is_top() { outer } else { CORNER_GAP };
    let vx = if corner.is_left() { outer } else { CORNER_GAP };
    let vy = if corner.is_top() { outer } else { 0.0 };
    [
        (hx, hy, CORNER_ARM, CORNER_STROKE),
        (vx, vy, CORNER_STROKE, CORNER_ARM),
    ]
}

/// 折角命中盒在图片坐标系里的矩形 `(x0, y0, x1, y1)`：
/// 内沿贴合图片外缘（0px 压图），外缘不超过舞台留白。
pub(crate) fn corner_hit_box(corner: ImageCorner, img_w: f32, img_h: f32) -> (f32, f32, f32, f32) {
    let size = CORNER_HANDLE_SIZE;
    let offset = CORNER_HANDLE_OFFSET;
    let (x0, x1) = if corner.is_left() {
        (-offset, size - offset)
    } else {
        (img_w - size + offset, img_w + offset)
    };
    let (y0, y1) = if corner.is_top() {
        (-offset, size - offset)
    } else {
        (img_h - size + offset, img_h + offset)
    };
    (x0, y0, x1, y1)
}

/// 折角手柄颜色：亮色低不透明度中性灰、暗色柔和浅灰；悬停折角或拖拽中提亮到 ~0.68。
pub(crate) fn corner_handle_color(is_dark: bool, active: bool) -> Hsla {
    let alpha = if active {
        0.68
    } else if is_dark {
        0.40
    } else {
        0.34
    };
    if is_dark {
        alpha_mul(rgb(0xF4F4F5).into(), alpha)
    } else {
        alpha_mul(rgb(0x18181B).into(), alpha)
    }
}

/// 清空某张图片的自定义宽度（双击折角或右键「恢复默认宽度」共用），返回是否有变化。
pub(crate) fn clear_image_width_pct(
    widths: &mut std::collections::BTreeMap<String, u8>,
    dest: &str,
) -> bool {
    widths.remove(dest).is_some()
}
