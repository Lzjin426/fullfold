//! 透明图预览棋盘格共享绘制原语：低对比柔和棋盘格 + 圆角安全裁切。

use gpui_kit::*;

/// 透明图预览专属低对比柔和棋盘格衬底：铺满父容器并裁圆角，垫在透明图像层之后。
/// 仅由详情 / 快看 / 独立对照窗的图像区域调用，网格卡片使用 `palette::thumb_grid_surface`。
pub(crate) fn checkerboard_backdrop(is_dark: bool, radius: f32) -> AnyElement {
    let (base, alt) = crate::palette::checkerboard_colors(is_dark);
    let cell = crate::palette::CHECKERBOARD_CELL_PX;
    div()
        .absolute()
        .inset_0()
        .size_full()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_checkerboard(bounds, window, base, alt, cell, radius);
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
