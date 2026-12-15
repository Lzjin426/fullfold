//! 阅读标注：8 色双主题色板、点击命中、单行浮条、正文叠层与朴浮边注。
//!
//! 本模块只放纯逻辑与小块渲染，不向第三方 `gpui-base` 打补丁：点击命中走
//! `TextViewState::source_offset_for_point`，实底横线/波浪线走
//! `bounds_for_source_offset` + 原生 `Window::paint_underline`。

use std::ops::Range;

use fullfold_core::highlight::HighlightStyle;
use gpui_kit::component::text::CaretAffinity;

use crate::palette::Palette;

use super::*;

pub(crate) mod actions;
pub(crate) mod layout;
pub(crate) mod margin;
pub(crate) mod overlay;
pub(crate) mod palette;
pub(crate) mod peek;
pub(crate) mod toolbar;

/// 一条标注在当前展示文本里的几何与内容快照。
#[derive(Clone, Debug)]
pub(crate) struct AnnotationView {
    pub id: String,
    /// 展示用 Markdown 的字节区间；`None` 表示尚未/无法锚定到纯净正文。
    pub display: Option<Range<usize>>,
    pub quote: String,
    pub note: String,
    pub color: String,
    pub style: HighlightStyle,
    /// 只存在于网页快照、纯净正文里没有精确锚点。
    pub snapshot_only: bool,
}

impl AnnotationView {
    pub(crate) fn is_empty_note(&self) -> bool {
        self.note.trim().is_empty()
    }
}

/// 当前展示文本里所有标注的视图快照（保持数据顺序）。
pub(crate) fn annotation_views(clip: &ClipReaderState) -> Vec<AnnotationView> {
    let Some(item) = clip.item.as_ref() else {
        return Vec::new();
    };
    let Some(display) = clip.display_markdown.as_deref() else {
        return Vec::new();
    };
    item.highlights
        .iter()
        .map(|hl| {
            let display_range = resolve_highlight_source_range(
                clip.markdown.as_deref().unwrap_or_default(),
                hl,
            )
            .map(|range| clip.indent_map.to_display(range))
            .filter(|range| {
                range.start < range.end
                    && range.end <= display.len()
                    && display.is_char_boundary(range.start)
                    && display.is_char_boundary(range.end)
            });
            AnnotationView {
                id: hl.id.clone(),
                display: display_range,
                quote: hl.quote.clone(),
                note: hl.note.clone(),
                color: fullfold_core::highlight::normalize_color_key(&hl.color).to_string(),
                style: hl.style,
                snapshot_only: hl.start == hl.end,
            }
        })
        .collect()
}

/// 命中测试：`offset` 是点击处的源码 caret 偏移，`upstream` 表示 caret 位于
/// 点中字符的前一侧。重叠标注取跨度更窄者，与「后画者在上」的视觉顺序一致。
pub(crate) fn hit_annotation(
    ranges: &[(String, Range<usize>)],
    offset: usize,
    upstream: bool,
) -> Option<String> {
    // caret 在前一字（Upstream）时先看 offset-1；否则先看 offset 本身。
    // 主探针一旦命中便停止，避免「点在窄标注左边一个字」被右邻窄标注抢走。
    let mut probes = [Some(offset), None];
    if upstream {
        probes[0] = offset.checked_sub(1);
        probes[1] = Some(offset);
    } else {
        probes[1] = offset.checked_add(1);
    }
    let mut best: Option<(usize, &str)> = None;
    for probe in probes.into_iter().flatten() {
        for (id, range) in ranges {
            if range.start >= range.end {
                continue;
            }
            let inside = probe >= range.start && probe < range.end;
            if !inside {
                continue;
            }
            let width = range.end - range.start;
            if best.is_none_or(|(best_width, _)| width <= best_width) {
                best = Some((width, id.as_str()));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.map(|(_, id)| id.to_string())
}

/// 把当前标注整理成 `(id, display range)` 列表，供鼠标命中直接扫描。
pub(crate) fn anchored_ranges(views: &[AnnotationView]) -> Vec<(String, Range<usize>)> {
    views
        .iter()
        .filter_map(|view| view.display.clone().map(|range| (view.id.clone(), range)))
        .collect()
}

/// 窗口坐标 → 源码 caret → 命中标注。利用 `gpui-base` 原生 hit-test，
/// 不再自己维护另一套文本几何。
pub(crate) fn hit_at_point(
    tv: &Entity<TextViewState>,
    ranges: &[(String, Range<usize>)],
    position: Point<Pixels>,
    cx: &Context<AppView>,
) -> Option<String> {
    let state = tv.read(cx);
    let hit = state.source_offset_for_point(position)?;
    hit_annotation(
        ranges,
        hit.offset(),
        matches!(hit.affinity(), CaretAffinity::Upstream),
    )
}

/// 标注第一行在窗口中的矩形；用于浮条/边注卡锚点，未绘制时返回 `None`。
pub(crate) fn highlight_bounds(
    tv: &Entity<TextViewState>,
    display: &Range<usize>,
    cx: &Context<AppView>,
) -> Option<Bounds<Pixels>> {
    let state = tv.read(cx);
    state.bounds_for_source_offset(display.start, CaretAffinity::Downstream)
}

/// 点击已有标注时，记录浮条锚点：优先用真实首行矩形，退化为点击位置。
pub(crate) fn popover_anchor_point(
    tv: Option<&Entity<TextViewState>>,
    display: Option<&Range<usize>>,
    fallback: Point<Pixels>,
    cx: &Context<AppView>,
) -> Point<Pixels> {
    match (tv, display) {
        (Some(tv), Some(display)) => highlight_bounds(tv, display, cx)
            .map(|bounds| point(bounds.center().x, bounds.top()))
            .unwrap_or(fallback),
        _ => fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::hit_annotation;

    fn ranges() -> Vec<(String, std::ops::Range<usize>)> {
        vec![
            ("wide".into(), 0..100),
            ("narrow".into(), 10..20),
            ("other".into(), 40..60),
        ]
    }

    #[::core::prelude::v1::test]
    fn overlapping_annotation_prefers_the_narrower_range() {
        assert_eq!(hit_annotation(&ranges(), 12, false).as_deref(), Some("narrow"));
        assert_eq!(hit_annotation(&ranges(), 45, false).as_deref(), Some("other"));
        assert_eq!(hit_annotation(&ranges(), 80, false).as_deref(), Some("wide"));
    }

    #[::core::prelude::v1::test]
    fn boundary_clicks_resolve_from_either_caret_side() {
        // 点击「窄标注」最后一字的右缘：downstream caret 落在 end，回溯一字命中。
        assert_eq!(hit_annotation(&ranges(), 20, true).as_deref(), Some("narrow"));
        // 点击范围之前/之后不误命中。
        assert_eq!(hit_annotation(&ranges(), 200, false), None);
        assert_eq!(hit_annotation(&ranges(), 9, false).as_deref(), Some("wide"));
    }

    #[::core::prelude::v1::test]
    fn invalid_and_empty_ranges_are_ignored() {
        let bad = vec![
            ("empty".into(), 5..5),
            ("reversed".into(), 9..3),
            ("ok".into(), 2..4),
        ];
        assert_eq!(hit_annotation(&bad, 3, false).as_deref(), Some("ok"));
    }
}
