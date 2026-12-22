//! 实底横线 / 波浪线的正文叠加层。
//!
//! 不碰第三方源码：用 `TextViewState::bounds_for_source_offset` 取得每一行
//! 文字的真实矩形，再在阅读器画布上调用原生 `Window::paint_underline`。
//! 底色高亮仍走 `set_range_highlights`，两者分层绘制，互不吞并。

use std::ops::Range;

use fullfold_core::highlight::HighlightStyle;

use super::*;

/// 一段横线（同一视觉行）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UnderlineSegment {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

fn next_char_boundary(source: &str, offset: usize, end: usize) -> usize {
    if offset >= end {
        return end;
    }
    let step = source[offset..]
        .chars()
        .next()
        .map(char::len_utf8)
        .unwrap_or(1);
    (offset + step).min(end)
}

/// 把一条源码区间拆成逐行矩形。源码坐标是展示用 Markdown（含首行缩进）。
fn collect_segments(
    bounds: impl Fn(usize, CaretAffinity) -> Option<Bounds<Pixels>>,
    source: &str,
    range: Range<usize>,
) -> Vec<UnderlineSegment> {
    let mut out: Vec<UnderlineSegment> = Vec::new();
    if range.start >= range.end
        || range.end > source.len()
        || !source.is_char_boundary(range.start)
        || !source.is_char_boundary(range.end)
    {
        return out;
    }
    let mut current: Option<UnderlineSegment> = None;
    let mut offset = range.start;
    while offset < range.end {
        let next = next_char_boundary(source, offset, range.end);
        let (Some(start_box), Some(end_box)) = (
            bounds(offset, CaretAffinity::Downstream),
            bounds(next, CaretAffinity::Upstream),
        ) else {
            offset = next;
            continue;
        };
        let same_row = (start_box.top().as_f32() - end_box.top().as_f32()).abs() < 0.5;
        if same_row {
            let segment = UnderlineSegment {
                top: start_box.top().as_f32(),
                bottom: start_box.bottom().as_f32(),
                left: start_box.left().as_f32().min(end_box.left().as_f32()),
                right: start_box.left().as_f32().max(end_box.left().as_f32()),
            };
            match &mut current {
                Some(existing)
                    if (existing.top - segment.top).abs() < 0.5
                        && (existing.bottom - segment.bottom).abs() < 0.5 =>
                {
                    existing.left = existing.left.min(segment.left);
                    existing.right = existing.right.max(segment.right);
                }
                _ => {
                    if let Some(existing) = current.take() {
                        if existing.right > existing.left + 0.5 {
                            out.push(existing);
                        }
                    }
                    current = Some(segment);
                }
            }
        } else if let Some(existing) = current.take() {
            if existing.right > existing.left + 0.5 {
                out.push(existing);
            }
        }
        offset = next;
    }
    if let Some(existing) = current {
        if existing.right > existing.left + 0.5 {
            out.push(existing);
        }
    }
    out
}

/// 端点未绘制时保留缺失信息，不能用可见的中间行冒充首末行。
#[derive(Debug, PartialEq)]
pub(crate) struct SelectionBounds {
    pub top: Option<f32>,
    pub bottom: Option<f32>,
    pub horizontal: Option<(f32, f32)>,
}

pub(crate) fn selection_bounds(
    source: &str,
    range: Range<usize>,
    bounds: impl Fn(usize, CaretAffinity) -> Option<Bounds<Pixels>>,
) -> SelectionBounds {
    let top = bounds(range.start, CaretAffinity::Downstream).map(|b| b.top().as_f32());
    let bottom = bounds(range.end, CaretAffinity::Upstream).map(|b| b.bottom().as_f32());
    // 跨屏时避免全选长文逐字遍历全部未绘制的行。
    let horizontal = if top.is_none() || bottom.is_none() {
        None
    } else {
        collect_segments(bounds, source, range)
            .into_iter()
            .map(|row| (row.left, row.right))
            .reduce(|(l, r), (x, y)| (l.min(x), r.max(y)))
    };
    SelectionBounds {
        top,
        bottom,
        horizontal,
    }
}

impl SelectionBounds {
    /// 只读预览和输入气泡同样避开多行选区。跨屏未绘制端取阅读区对应边缘。
    pub(super) fn anchor(&self, view: crate::overlay_pos::Rect) -> crate::overlay_pos::Rect {
        let (left, right) = self.horizontal.unwrap_or((view.x, view.right()));
        let top = self.top.unwrap_or(view.y);
        let bottom = self.bottom.unwrap_or(view.bottom());
        crate::overlay_pos::Rect::new(left, top, right - left, (bottom - top).max(0.))
    }
}

/// 线条和批注末尾圆点共用绘制层，不参与正文布局。
#[derive(Clone, Debug)]
pub(crate) struct UnderlineItem {
    pub range: Range<usize>,
    pub color: Hsla,
    pub style: HighlightStyle,
    pub has_note: bool,
    pub thickness: f32,
}

/// 筛选有线条或带批注的标注（不读取文本几何）。
pub(crate) fn underline_items(
    views: &[AnnotationView],
    is_dark: bool,
    active: Option<&str>,
    hovered: Option<&str>,
) -> Vec<UnderlineItem> {
    let mut out = Vec::new();
    for view in views {
        let has_note = !view.note.trim().is_empty();
        if view.style == HighlightStyle::Highlight && !has_note {
            continue;
        }
        let Some(range) = view.display.clone() else {
            continue;
        };
        let emphasized = active == Some(view.id.as_str()) || hovered == Some(view.id.as_str());
        out.push(UnderlineItem {
            range,
            color: palette::line(&view.color, is_dark),
            style: view.style,
            has_note,
            thickness: if emphasized { 2.5 } else { 2.0 },
        });
    }
    out
}

/// 让画布在 paint 阶段读取 TextView 本帧刚记录的行盒并逐段调用原生横线绘制。
///
/// 画布排在 TextView 子节点之后且同为 paint 阶段：TextView 在 paint 中刷新
/// 本帧 hit-test 行盒后，这里再取 `bounds_for_source_offset`，避免边注开关/
/// 改宽度后横线停留在上一帧的旧坐标。
pub(crate) fn underline_layer(
    tv: Entity<TextViewState>,
    display_markdown: String,
    items: Vec<UnderlineItem>,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            let state = tv.read(cx);
            for item in &items {
                // 仅在真实末端可见时画一个点，不能标在跨屏区间的中间行。
                if item.has_note {
                    if let Some(end) =
                        state.bounds_for_source_offset(item.range.end, CaretAffinity::Upstream)
                    {
                        let d = px(crate::ui::metrics::SPACE_4);
                        let pos = point(end.left() + d * 0.5, end.bottom() - d * 2.);
                        window.paint_quad(
                            fill(Bounds::new(pos, size(d, d)), alpha_mul(item.color, 0.6))
                                .corner_radii(d * 0.5),
                        );
                    }
                }
                if item.style == HighlightStyle::Highlight {
                    continue;
                }
                let segments = collect_segments(
                    |offset, affinity| state.bounds_for_source_offset(offset, affinity),
                    &display_markdown,
                    item.range.clone(),
                );
                if segments.is_empty() {
                    continue;
                }
                let style = UnderlineStyle {
                    thickness: px(item.thickness),
                    color: Some(item.color),
                    wavy: item.style == HighlightStyle::Wavy,
                };
                for segment in &segments {
                    let width = segment.right - segment.left;
                    if width <= 0.5 {
                        continue;
                    }
                    // 行盒底部往上 4px：避开字母降部，看起来像一条贴字底横线。
                    let y = (segment.bottom - 4.0).max(segment.top + 1.0);
                    window.paint_underline(point(px(segment.left), px(y)), px(width), &style);
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn only_highlights_have_fill_and_lines_emphasize_without_reflow() {
        for dark in [false, true] {
            for style in [
                HighlightStyle::Highlight,
                HighlightStyle::Underline,
                HighlightStyle::Wavy,
            ] {
                let mut view = AnnotationView {
                    id: "a".into(),
                    display: Some(0..3),
                    quote: "字".into(),
                    note: "批注".into(),
                    color: "yellow".into(),
                    style,
                    snapshot_only: false,
                };
                for (active, hovered) in [(None, None), (Some("a"), None), (None, Some("a"))] {
                    let emphasized = active.is_some() || hovered.is_some();
                    let bg = palette::mark_background(style, &view.color, dark, emphasized);
                    assert_eq!(bg.is_some(), style == HighlightStyle::Highlight);
                    let items = underline_items(std::slice::from_ref(&view), dark, active, hovered);
                    assert!(items[0].has_note);
                    assert_eq!(items[0].style, style);
                    assert_eq!(items[0].thickness, if emphasized { 2.5 } else { 2. });
                }
                view.note = "  ".into();
                assert!(
                    underline_items(&[view], dark, None, None)
                        .iter()
                        .all(|i| !i.has_note)
                );
            }
        }
    }
}
