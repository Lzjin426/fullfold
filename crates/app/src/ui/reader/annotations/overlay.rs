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

/// 一条标注的横线绘制规格。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UnderlineSpec {
    pub segments: Vec<UnderlineSegment>,
    pub color: Hsla,
    pub wavy: bool,
    pub thickness: f32,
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
    state: &TextViewState,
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
            state.bounds_for_source_offset(offset, CaretAffinity::Downstream),
            state.bounds_for_source_offset(next, CaretAffinity::Upstream),
        ) else {
            offset = next;
            continue;
        };
        let same_row = (start_box.top().as_f32() - end_box.top().as_f32()).abs() < 0.5;
        if same_row {
            let segment = UnderlineSegment {
                top: start_box.top().as_f32(),
                bottom: start_box.bottom().as_f32(),
                left: start_box.left().as_f32(),
                right: end_box.left().as_f32(),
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

/// 一条待绘制的横线标注（几何在画布 prepaint 阶段现取，紧跟正文最新排版）。
#[derive(Clone, Debug)]
pub(crate) struct UnderlineItem {
    pub range: Range<usize>,
    pub color: Hsla,
    pub wavy: bool,
    pub thickness: f32,
}

/// 从当前标注视图筛选出实底横线 / 波浪线条目（不读取文本几何）。
pub(crate) fn underline_items(
    views: &[AnnotationView],
    is_dark: bool,
    active: Option<&str>,
    hovered: Option<&str>,
) -> Vec<UnderlineItem> {
    let mut out = Vec::new();
    for view in views {
        if view.style == HighlightStyle::Highlight {
            continue;
        }
        let Some(range) = view.display.clone() else {
            continue;
        };
        let emphasized = active == Some(view.id.as_str()) || hovered == Some(view.id.as_str());
        out.push(UnderlineItem {
            range,
            color: palette::line(&view.color, is_dark),
            wavy: view.style == HighlightStyle::Wavy,
            thickness: if emphasized { 3.0 } else { 2.0 },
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
                let segments = collect_segments(&state, &display_markdown, item.range.clone());
                if segments.is_empty() {
                    continue;
                }
                let style = UnderlineStyle {
                    thickness: px(item.thickness),
                    color: Some(item.color),
                    wavy: item.wavy,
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
    fn underline_style_carries_wavy_and_thickness() {
        let style = UnderlineStyle {
            thickness: px(3.0),
            color: Some(rgb(0xEAB308).into()),
            wavy: true,
        };
        assert!(style.wavy);
        assert_eq!(style.thickness, px(3.0));
    }
}
