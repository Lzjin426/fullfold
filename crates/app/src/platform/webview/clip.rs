//! 原生 WebView 裁剪区域的跨端纯几何：矩形精确并集与 macOS 命中区换算。

use super::freeze::LogicalRect;

/// 合并多块裁剪矩形为互不重叠的精确并集（坐标压缩 + 水平/垂直合并）。
/// 用于 Win32 `SetWindowRgn` 与跨端裁剪回归；不丢块、不重复覆盖。
#[doc(hidden)]
pub fn merge_clip_rects(rects: &[(i32, i32, u32, u32)]) -> Vec<(i32, i32, u32, u32)> {
    let min = i64::from(i32::MIN);
    let max = i64::from(i32::MAX);
    let mut bounds: Vec<(i64, i64, i64, i64)> = Vec::new();
    for &(x, y, w, h) in rects {
        if w == 0 || h == 0 {
            continue;
        }
        let x0 = i64::from(x).clamp(min, max);
        let y0 = i64::from(y).clamp(min, max);
        let x1 = i64::from(x).saturating_add(i64::from(w)).clamp(min, max);
        let y1 = i64::from(y).saturating_add(i64::from(h)).clamp(min, max);
        if x1 > x0 && y1 > y0 {
            bounds.push((x0, y0, x1, y1));
        }
    }
    if bounds.is_empty() {
        return Vec::new();
    }
    let mut xs: Vec<i64> = bounds.iter().flat_map(|&(x0, _, x1, _)| [x0, x1]).collect();
    let mut ys: Vec<i64> = bounds.iter().flat_map(|&(_, y0, _, y1)| [y0, y1]).collect();
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    let nx = xs.len().saturating_sub(1);
    let ny = ys.len().saturating_sub(1);
    let mut covered = vec![vec![false; nx]; ny];
    for row in 0..ny {
        let (y0, y1) = (ys[row], ys[row + 1]);
        for &(rx0, ry0, rx1, ry1) in &bounds {
            if ry0 <= y0 && y1 <= ry1 {
                for (col, pair) in xs.windows(2).enumerate() {
                    if rx0 <= pair[0] && pair[1] <= rx1 {
                        covered[row][col] = true;
                    }
                }
            }
        }
    }
    let mut out: Vec<(i32, i32, u32, u32)> = Vec::new();
    // 每行先合并连续覆盖的列，再把相邻行同宽区段垂直合并。
    let mut open: Vec<(usize, usize, usize, usize)> = Vec::new();
    for row in 0..ny {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut start: Option<usize> = None;
        for col in 0..nx {
            if covered[row][col] {
                if start.is_none() {
                    start = Some(col);
                }
            } else if let Some(s) = start.take() {
                runs.push((s, col));
            }
        }
        if let Some(s) = start {
            runs.push((s, nx));
        }
        let mut next_open = Vec::new();
        for (s, e) in runs {
            if let Some(pos) = open
                .iter()
                .position(|&(os, oe, _, end)| os == s && oe == e && end == row)
            {
                let (os, oe, start_row, _) = open.remove(pos);
                next_open.push((os, oe, start_row, row + 1));
            } else {
                next_open.push((s, e, row, row + 1));
            }
        }
        for (s, e, start_row, end_row) in open.drain(..) {
            push_clip_piece(&mut out, &xs, &ys, s, e, start_row, end_row);
        }
        open = next_open;
    }
    for (s, e, start_row, end_row) in open {
        push_clip_piece(&mut out, &xs, &ys, s, e, start_row, end_row);
    }
    out
}

fn push_clip_piece(
    out: &mut Vec<(i32, i32, u32, u32)>,
    xs: &[i64],
    ys: &[i64],
    x_start: usize,
    x_end: usize,
    y_start: usize,
    y_end: usize,
) {
    let x0 = xs[x_start] as i32;
    let x1 = xs[x_end] as i32;
    let y0 = ys[y_start] as i32;
    let y1 = ys[y_end] as i32;
    if x1 > x0 && y1 > y0 {
        out.push((x0, y0, (x1 as i64 - x0 as i64) as u32, (y1 as i64 - y0 as i64) as u32));
    }
}

/// 父视图坐标（左上原点逻辑点）换算成 AppKit 父视图 frame 的 y（未翻转父视图为左下原点）。
#[doc(hidden)]
pub fn parent_frame_origin_y(
    origin_y: f64,
    height: f64,
    parent_height: f64,
    parent_flipped: bool,
) -> f64 {
    if parent_flipped {
        origin_y
    } else {
        parent_height - origin_y - height
    }
}

/// 物理裁剪矩形（相对 WebView 左上角、物理像素）换算为 CALayer mask 子层 frame（点）。
/// 真窗实测 macOS mask 子层按 bottom-up 解释（即使承载视图 `isFlipped` 与
/// `layer.isGeometryFlipped` 均为 true），故 macOS 调用方固定传 `false`，
/// 用 `y = layer_height - y - h` 显式翻转；参数保留供纯几何回归覆盖两条分支。
#[doc(hidden)]
pub fn layer_mask_piece_frame(
    rect: (i32, i32, u32, u32),
    scale: f32,
    layer_height: f64,
    layer_flipped: bool,
) -> (f64, f64, f64, f64) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    let x = rect.0 as f64 / scale;
    let y = rect.1 as f64 / scale;
    let w = rect.2 as f64 / scale;
    let h = rect.3 as f64 / scale;
    let y = if layer_flipped {
        y
    } else {
        layer_height - y - h
    };
    (x, y, w, h)
}

/// 把相对 WebView 左上角的物理裁剪矩形换算为逻辑命中区（macOS 命中测试共用）。
#[doc(hidden)]
pub fn local_hit_rects(rects: &[(i32, i32, u32, u32)], scale: f32) -> Vec<LogicalRect> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    rects
        .iter()
        .filter_map(|&(x, y, w, h)| {
            if w == 0 || h == 0 {
                return None;
            }
            Some(LogicalRect::new(
                (x as f64 / scale) as f32,
                (y as f64 / scale) as f32,
                (w as f64 / scale) as f32,
                (h as f64 / scale) as f32,
            ))
        })
        .collect()
}

/// 命中区并集是否包含该点（macOS 被裁掉区域必须穿透点击给 GPUI）。
#[doc(hidden)]
pub fn hit_region_contains(rects: &[LogicalRect], point: (f32, f32)) -> bool {
    rects.iter().any(|rect| {
        rect.w > 0.0
            && rect.h > 0.0
            && point.0 >= rect.x
            && point.0 < rect.x + rect.w
            && point.1 >= rect.y
            && point.1 < rect.y + rect.h
    })
}
