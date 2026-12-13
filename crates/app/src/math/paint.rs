//! Drawing laid-out math.

use super::*;

impl Math {
    /// 实际绘制内容的上下边界（向上为正），比排版层的 h/d 更可靠：
    /// textstyle 的分式、根号 SVG 可能伸出 vlist 的 strut，行内盒子要按墨迹来定，
    /// 否则会被行盒或元素边界裁掉顶部。
    pub fn ink_bounds(&self) -> (f32, f32) {
        let mut ascent = self.ascent;
        let mut depth = self.depth;
        for item in &self.items {
            match item {
                Item::Text { y, line, .. } => {
                    ascent = ascent.max(f32::from(line.ascent) - *y);
                    depth = depth.max(*y + f32::from(line.descent));
                }
                Item::Rect { y, h, .. } | Item::Svg { y, h, .. } => {
                    ascent = ascent.max(-y);
                    depth = depth.max(y + h);
                }
            }
        }
        (ascent, depth)
    }

    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for it in &self.items {
            match it {
                Item::Text { x, y, line } => {
                    let lh = line.ascent + line.descent;
                    let _ = line.paint(point(origin.x + px(*x), origin.y + px(*y) - line.ascent), lh, TextAlign::Left, None, window, cx);
                }
                Item::Rect { x, y, w, h, color } => {
                    // a rule (a fraction's bar, 0.04em: under a pixel) lies on whole device pixels, at least one:
                    // a quad fills only the pixels whose centres it covers, so a thinner one or one between two
                    // rows vanished, by where the equation sat (`\frac{N}{2}` with no bar, `\frac{n}{2}` with one)
                    let s = window.scale_factor();
                    let (x0, x1) = on_pixels(f32::from(origin.x) + x, *w, s);
                    let (y0, y1) = on_pixels(f32::from(origin.y) + y, *h, s);
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))), *color));
                }
                Item::Svg { x, y, w, h, key, data, color } => {
                    let b = Bounds::new(point(origin.x + px(*x), origin.y + px(*y)), size(px(*w), px(*h)));
                    let _ = window.paint_svg(
                        b,
                        key.clone(),
                        Some(data.as_slice()),
                        TransformationMatrix::unit(),
                        *color,
                        cx,
                    );
                }
            }
        }
    }
}
