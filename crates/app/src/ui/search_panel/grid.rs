//! 搜索第三版图像结果 3 列缩略图网格（对照 `.skill-work/search/qa/1360full` 与 `fine.css`）。
//!
//! 仅使用真实图像缩略图（经外层 `BudgetedImageCache` 缓存），保留扁平下标 `flat` 供键盘/点击复用。

use std::borrow::Cow;

use super::sources::item_source_marker;
use super::*;
use gpui_kit::prelude::FluentBuilder;

pub(super) const GRID_COLS: usize = 3;
pub(super) const GRID_GAP: f32 = 6.0;
pub(super) const GRID_PAD_X: f32 = 6.0;
pub(super) const GRID_PAD_TOP: f32 = 5.0;
pub(super) const GRID_PAD_BOTTOM: f32 = 4.0;
const TILE_ASPECT: f32 = 1.57;
const TILE_RADIUS: f32 = 9.0;

/// 把单行展示文本里的 `\r\n`/`\r`/`\n` 压成空格，避免 GPUI 单行 `shape_line` 拒绝换行。
pub(super) fn single_line_text(text: &str) -> Cow<'_, str> {
    if !text.contains('\r') && !text.contains('\n') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\n' => out.push(' '),
            _ => out.push(ch),
        }
    }
    Cow::Owned(out)
}

/// 单行规整并同步重映射高亮字节区间；`\r\n` 合并为一个空格。
pub(super) fn single_line_with_spans(
    text: &str,
    spans: Vec<(usize, usize)>,
) -> (String, Vec<(usize, usize)>) {
    if !text.contains('\r') && !text.contains('\n') {
        return (text.to_string(), spans);
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut map = vec![0usize; text.len() + 1];
    let mut i = 0;
    while i < bytes.len() {
        map[i] = out.len();
        match bytes[i] {
            b'\r' => {
                out.push(' ');
                if bytes.get(i + 1) == Some(&b'\n') {
                    map[i + 1] = out.len();
                    i += 2;
                } else {
                    i += 1;
                }
            }
            b'\n' => {
                out.push(' ');
                i += 1;
            }
            _ => {
                let ch = text[i..].chars().next().expect("char boundary");
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    map[text.len()] = out.len();
    let mapped = spans
        .into_iter()
        .filter_map(|(b, e)| {
            let nb = map[b.min(text.len())];
            let ne = map[e.min(text.len())];
            (ne > nb).then_some((nb, ne))
        })
        .collect();
    (out, mapped)
}

/// 用 GPUI `TextSystem::shape_line` 精确测量单行文本像素宽度（与真实渲染同源；入口先规整换行）。
fn shape_line_width(
    text_system: &WindowTextSystem,
    rem_size: Pixels,
    style: &TextStyle,
    text: &str,
) -> f32 {
    let text = single_line_text(text);
    if text.is_empty() {
        return 0.0;
    }
    let len = text.len();
    let font_size = style.font_size.to_pixels(rem_size);
    text_system
        .shape_line(
            SharedString::from(text.into_owned()),
            font_size,
            &[style.to_run(len)],
            None,
        )
        .width
        .as_f32()
}

pub(super) fn measure_line_width(window: &Window, style: &TextStyle, text: &str) -> f32 {
    shape_line_width(window.text_system(), window.rem_size(), style, text)
}

/// 按给定像素宽度上限在 UTF-8 字符边界二分截断并追加 `…`，避免 `StyledText` 尾字半截裁切。
/// 入口先规整换行，测量、截断与返回文本共用同一份单行文本。
pub(super) fn ellipsize_to_width<F: Fn(&str) -> f32>(text: &str, max_w: f32, measure: F) -> String {
    let text = single_line_text(text);
    if text.is_empty() || max_w <= 0.0 || measure(text.as_ref()) <= max_w {
        return text.into_owned();
    }
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut lo = 0usize;
    let mut hi = boundaries.len().saturating_sub(1);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let candidate = format!("{}…", text[..boundaries[mid]].trim_end());
        if measure(&candidate) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    format!("{}…", text[..boundaries[lo]].trim_end())
}

/// 将高亮字节区间裁剪到截断后的合法前缀边界内（不包含末尾 `…`）。
pub(super) fn clamp_highlight_spans(
    spans: Vec<(usize, usize)>,
    prefix_bytes: usize,
) -> Vec<(usize, usize)> {
    spans
        .into_iter()
        .filter_map(|(b, e)| {
            if b >= prefix_bytes {
                None
            } else {
                let end = e.min(prefix_bytes);
                (end > b).then_some((b, end))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::render::split_snippet;
    use super::super::title_highlight_spans;
    use super::{
        clamp_highlight_spans, ellipsize_to_width, shape_line_width, single_line_text,
        single_line_with_spans,
    };
    use gpui_kit::{px, NoopTextSystem, TextSystem, TextStyle, WindowTextSystem};

    fn fake_w(s: &str) -> f32 {
        s.chars().map(|c| if c.is_ascii() { 7.0 } else { 13.0 }).sum()
    }

    #[::core::prelude::v1::test]
    fn ellipsize_keeps_whole_chars_and_fits_budget() {
        assert_eq!(ellipsize_to_width("短标题", 100.0, fake_w), "短标题");
        let long = "活 DOM 提取 vs 裸 HTML：现代网页剪藏为何必须运行在真实标签页内";
        let out = ellipsize_to_width(long, 180.0, fake_w);
        assert!(out.ends_with('…'), "{out}");
        assert!(fake_w(&out) <= 180.0, "width={}", fake_w(&out));
        assert!(long.starts_with(out.trim_end_matches('…')));
        assert_eq!(clamp_highlight_spans(vec![(0, 6), (8, 12)], 6), vec![(0, 6)]);
    }

    #[::core::prelude::v1::test]
    fn single_line_measure_normalizes_newline_hit_and_item_titles() {
        // 旧链路把带换行的 hit.title / item.title 直接交给 shape_line，debug_assert 会 panic。
        let system = WindowTextSystem::new(Arc::new(TextSystem::new(Arc::new(NoopTextSystem::new()))));
        let style = TextStyle::default();
        let plain = shape_line_width(&system, px(16.), &style, "第一行 第二行");
        assert!(plain > 0.0);
        assert_eq!(shape_line_width(&system, px(16.), &style, "第一行\n第二行"), plain);
        assert_eq!(shape_line_width(&system, px(16.), &style, "第一行\r\n第二行"), plain);
        assert_eq!(single_line_text("第一行\r\n第二行\n尾巴").as_ref(), "第一行 第二行 尾巴");
        let fit = ellipsize_to_width("第一行\n第二行", 1000.0, |s| shape_line_width(&system, px(16.), &style, s));
        assert_eq!(fit, "第一行 第二行");
        let cut = ellipsize_to_width("第一行\n第二行", 60.0, |s| shape_line_width(&system, px(16.), &style, s));
        assert!(cut.ends_with('…'), "{cut}");
        assert!(shape_line_width(&system, px(16.), &style, &cut) <= 60.0);
        let (snippet, _) = split_snippet("\u{1}浏览器\u{2}\n剪藏");
        assert_eq!(snippet, "浏览器 剪藏");
        assert!(shape_line_width(&system, px(16.), &style, &snippet) > 0.0);
    }

    #[::core::prelude::v1::test]
    fn newline_titles_and_snippets_truncate_with_aligned_highlights() {
        let title = ellipsize_to_width("旧标题\r\n含换行\n与命中词", 200.0, fake_w);
        assert_eq!(title, "旧标题 含换行 与命中词");
        assert!(!title.contains(['\r', '\n']));
        let spans = title_highlight_spans(&title, "换行 命中");
        assert_eq!(spans.len(), 2);
        assert_eq!(&title[spans[0].0..spans[0].1], "换行");
        assert_eq!(&title[spans[1].0..spans[1].1], "命中");

        let raw = "前文\n\u{1}浏览器\u{2}剪藏\r\n第二行\n\u{1}数据\u{2}尾巴";
        let (text, spans) = split_snippet(raw);
        assert_eq!(text, "前文 浏览器剪藏 第二行 数据尾巴");
        assert!(!text.contains(['\r', '\n']));
        assert_eq!(spans.len(), 2);
        let got: Vec<&str> = spans.iter().map(|&(b, e)| &text[b..e]).collect();
        assert_eq!(got, vec!["浏览器", "数据"]);

        let short = ellipsize_to_width(&text, 90.0, fake_w);
        assert_eq!(short, "前文 浏览器…");
        let prefix = short.strip_suffix('…').map_or(short.len(), str::len);
        assert!(fake_w(&short) <= 90.0);
        let clamped = clamp_highlight_spans(spans, prefix);
        assert_eq!(clamped, vec![(7, 16)]);
        assert_eq!(&short[clamped[0].0..clamped[0].1], "浏览器");

        let long_title = "旧标题\n活 DOM 提取与现代网页剪藏全文";
        let cut = ellipsize_to_width(long_title, 120.0, fake_w);
        assert!(cut.ends_with('…'), "{cut}");
        assert!(!cut.contains(['\r', '\n']));
        assert!(fake_w(&cut) <= 120.0);
        let spans = title_highlight_spans(&cut, "DOM");
        assert_eq!(spans.len(), 1);
        assert_eq!(&cut[spans[0].0..spans[0].1], "DOM");

        let (spaced, mapped) = single_line_with_spans("甲\r\n乙丙", vec![(5, 8)]);
        assert_eq!(spaced, "甲 乙丙");
        assert_eq!(mapped, vec![(4, 7)]);
    }
}

/// 计算单列网格卡片的逻辑宽高，避免依赖不稳定的 flex 百分比。
pub(super) fn image_grid_tile_size(content_w: f32) -> (f32, f32) {
    let usable = (content_w - GRID_PAD_X * 2.0 - GRID_GAP * (GRID_COLS as f32 - 1.0)).max(120.0);
    let w = (usable / GRID_COLS as f32).floor();
    let h = (w / TILE_ASPECT).round().max(56.0);
    (w, h)
}

impl AppView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_search_image_grid(
        &mut self,
        p: &crate::palette::Palette,
        content_w: f32,
        title_hits: &[ItemSummary],
        thumb_paths: &[Option<PathBuf>],
        image_order: &[usize],
        selected: usize,
        multi_mode: bool,
        checked_ids: &[String],
        cx: &mut Context<Self>,
    ) -> Div {
        let (tile_w, tile_h) = image_grid_tile_size(content_w);
        let mut grid = v_flex().w_full().px(px(GRID_PAD_X)).pt(px(GRID_PAD_TOP)).pb(px(GRID_PAD_BOTTOM)).gap(px(GRID_GAP));
        for (row_ix, chunk) in image_order.chunks(GRID_COLS).enumerate() {
            let chunk_start = row_ix * GRID_COLS;
            let mut row = h_flex().w_full().gap(px(GRID_GAP)).items_center();
            for (offset, &ix) in chunk.iter().enumerate() {
                let flat = chunk_start + offset;
                let item = &title_hits[ix];
                let is_sel = selected == flat;
                let is_checked = multi_mode && checked_ids.contains(&item.id);
                let placeholder = item
                    .palette
                    .first()
                    .map(|hex| crate::palette::hex_to_hsla(hex))
                    .unwrap_or(p.subtle);
                let border_w = if is_sel { 2.0 } else { 1.0 };
                let r_inner = inner_border_radius(TILE_RADIUS, border_w);
                let key = format!("sp:tile:{flat}");
                let mut tile = div()
                    .id(key)
                    .relative()
                    .w(px(tile_w))
                    .h(px(tile_h))
                    .flex_shrink_0()
                    .rounded(px(TILE_RADIUS))
                    .overflow_hidden()
                    .bg(placeholder)
                    .cursor_pointer()
                    .when(is_sel, |d| d.border_2().border_color(p.accent))
                    .when(!is_sel, |d| {
                        d.border_1()
                            .border_color(p.divider)
                            .hover(|h| h.border_color(p.border))
                    })
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        this.handle_search_row_click(flat, ev.click_count(), window, cx);
                    }));
                if let Some(path) = thumb_paths[ix].as_deref() {
                    tile = tile.child(
                        crate::ui::widgets::asset_img(path)
                            .size_full()
                            .rounded(px(r_inner))
                            .object_fit(ObjectFit::Cover),
                    );
                } else {
                    tile = tile.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .px(px(6.))
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .text_ellipsis()
                            .child(single_line_text(&item.title).into_owned()),
                    );
                }
                if item.origin.is_some() {
                    tile = tile.child(
                        div()
                            .absolute()
                            .right(px(5.))
                            .bottom(px(5.))
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(hsla(0., 0., 0., 0.62))
                            .text_size(px(9.5))
                            .text_color(hsla(0., 0., 1., 0.94))
                            .child(item_source_marker(item)),
                    );
                }
                if multi_mode {
                    tile = tile.child(
                        div()
                            .absolute()
                            .top(px(5.))
                            .right(px(5.))
                            .w(px(18.))
                            .h(px(18.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_checked, |d| {
                                d.bg(p.text)
                                    .child(icon_el(IconName::Check, 11., p.canvas))
                            })
                            .when(!is_checked, |d| {
                                d.bg(hsla(0., 0., 0., 0.35))
                                    .border_1()
                                    .border_color(hsla(0., 0., 1., 0.85))
                            }),
                    );
                }
                row = row.child(tile);
            }
            grid = grid.child(row);
        }
        grid
    }
}
