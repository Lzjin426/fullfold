//! 透明图预览棋盘格共享原语：方案 A 锁定配色、圆角安全裁切与「切反色底」状态机。

use gpui_kit::*;

/// 透明图「切反色底」会话状态：默认跟随应用主题，点击一次反转，再点切回。
/// 切换图片（`reset_for_step`）与重开/关闭查看器（`reset_all` / 新建状态）都复位到默认。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CheckerboardToggle {
    inverted: bool,
}

impl CheckerboardToggle {
    pub(crate) fn is_inverted(self) -> bool {
        self.inverted
    }

    pub(crate) fn toggle(&mut self) {
        self.inverted = !self.inverted;
    }

    pub(crate) fn reset(&mut self) {
        self.inverted = false;
    }

    /// 当前生效的棋盘格方案是否取深色：默认跟随主题，反色后取反。
    pub(crate) fn scheme_is_dark(self, theme_is_dark: bool) -> bool {
        theme_is_dark ^ self.inverted
    }
}

/// 「切反色底」按钮仅在当前查看的是透明图时出现。
pub(crate) fn checkerboard_toggle_visible(image_transparent: bool) -> bool {
    image_transparent
}

/// 透明图预览棋盘格衬底：铺满父容器并裁圆角，垫在透明图像层之后。
/// 仅由详情 / 快看 / 独立对照窗（及单图灯箱）的图像区域调用；
/// 网格卡片使用 `palette::thumb_grid_surface` 与 `thumb_grid_border`。
/// `scheme_is_dark` 为当前生效的棋盘格方案（应用主题经 `CheckerboardToggle` 反色后）。
pub(crate) fn checkerboard_backdrop(scheme_is_dark: bool, radius: f32) -> AnyElement {
    let scheme = crate::palette::checkerboard_scheme(scheme_is_dark);
    let cell = crate::palette::CHECKERBOARD_CELL_PX;
    div()
        .absolute()
        .inset_0()
        .size_full()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_checkerboard(bounds, window, scheme.base, scheme.alt, cell, radius);
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .into_any_element()
}

fn paint_checkerboard(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    base: Hsla,
    alt: Hsla,
    cell: f32,
    radius: f32,
) {
    window.paint_quad(fill(bounds, base).corner_radii(px(radius)));
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    if width <= 0.0 || height <= 0.0 || cell <= 0.0 {
        return;
    }
    // 放大查看大图时同步放大格距：每轴封顶约 48 格，且只画交替格（≤ ~1152 个 quad/帧）。
    let cell = cell.max(width.max(height) / 48.0).max(4.0);
    let cols = (width / cell).ceil() as i32;
    let rows = (height / cell).ceil() as i32;
    for row in 0..rows {
        for col in 0..cols {
            if (row + col) % 2 == 0 {
                continue;
            }
            let x0 = col as f32 * cell;
            let y0 = row as f32 * cell;
            let x1 = (x0 + cell).min(width);
            let y1 = (y0 + cell).min(height);
            if radius > 0.0 && !rect_inside_rounded(x0, y0, x1, y1, width, height, radius) {
                continue;
            }
            window.paint_quad(fill(
                Bounds::new(
                    point(bounds.origin.x + px(x0), bounds.origin.y + px(y0)),
                    size(px(x1 - x0), px(y1 - y0)),
                ),
                alt,
            ));
        }
    }
}

/// 整个小格都落在圆角矩形内才绘制，避免自定义画布把方块涂出圆角外。
fn rect_inside_rounded(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    height: f32,
    radius: f32,
) -> bool {
    let r = radius.min(width * 0.5).min(height * 0.5);
    let inside = |x: f32, y: f32| -> bool {
        let dx = if x < r {
            r - x
        } else if x > width - r {
            x - (width - r)
        } else {
            0.0
        };
        let dy = if y < r {
            r - y
        } else if y > height - r {
            y - (height - r)
        } else {
            0.0
        };
        dx * dx + dy * dy <= r * r + 0.01
    };
    inside(x0, y0) && inside(x1, y0) && inside(x0, y1) && inside(x1, y1)
}
