//! 结果区渲染：类型分组标题 + 「查看全部」 + 图片 3 列网格 + 文章/视频/正文行。

use std::path::Path;

use super::frame;
use super::grid::{
    clamp_highlight_spans, ellipsize_to_width, image_grid_tile_size, measure_line_width,
    single_line_text, GRID_COLS, GRID_GAP, GRID_PAD_BOTTOM, GRID_PAD_TOP,
};
use super::model::{PanelGroupRows, PanelRowRef, PanelType};
use super::render::split_snippet;
use super::sources::{item_source_marker, item_subtitle, result_doc_icon, result_icon_box};
use super::*;
use gpui_kit::prelude::FluentBuilder;

const RESULT_ROW_RADIUS: f32 = crate::palette::RADIUS_CARD;
const RESULT_ICON_RADIUS: f32 = crate::palette::RADIUS_CONTROL;
const RESULT_TITLE_SIZE: f32 = 14.0;
const RESULT_TITLE_LH: f32 = 22.0;
const RESULT_SUBTITLE_SIZE: f32 = 12.0;
const RESULT_SUBTITLE_LH: f32 = 19.0;
const RESULT_MARKER_SIZE: f32 = 11.0;

/// 平铺选中行在结果列表内容坐标中的 (top, height)，与列表/网格布局常量一致。
pub fn search_selected_row_y_range(
    slices: &[PanelGroupRows],
    show_headers: bool,
    left_pane_w: f32,
    flat: usize,
) -> Option<(f32, f32)> {
    let mut y = frame::SEARCH_RESULT_LIST_PAD_TOP;
    let mut flat_start = 0usize;
    let mut first_header = true;
    for group in slices {
        if show_headers {
            y += if first_header {
                frame::SEARCH_RESULT_GROUP_HEADER_FIRST_H
            } else {
                frame::SEARCH_RESULT_GROUP_HEADER_H
            };
            first_header = false;
        }
        let len = group.rows.len();
        if group.kind == PanelType::Image {
            let grid_w = (left_pane_w - frame::SEARCH_RESULT_LIST_PAD_X * 2.0).max(180.0);
            let (_, tile_h) = image_grid_tile_size(grid_w);
            if flat >= flat_start && flat < flat_start + len {
                let row = (flat - flat_start) / GRID_COLS;
                let top = y + GRID_PAD_TOP + row as f32 * (tile_h + GRID_GAP);
                return Some((top, tile_h));
            }
            let rows = len.div_ceil(GRID_COLS);
            y += GRID_PAD_TOP
                + rows as f32 * tile_h
                + rows.saturating_sub(1) as f32 * GRID_GAP
                + GRID_PAD_BOTTOM;
        } else {
            if flat >= flat_start && flat < flat_start + len {
                let offset = flat - flat_start;
                return Some((
                    y + offset as f32 * frame::SEARCH_RESULT_ROW_H,
                    frame::SEARCH_RESULT_ROW_H,
                ));
            }
            y += len as f32 * frame::SEARCH_RESULT_ROW_H;
        }
        flat_start += len;
    }
    None
}

/// 返回搜索恢复时把选中行滚入视口的最小滚动目标；已可见返回 `None`。
pub fn search_selected_scroll_target(
    slices: &[PanelGroupRows],
    show_headers: bool,
    left_pane_w: f32,
    flat: usize,
    viewport_h: f32,
    current_top: f32,
) -> Option<f32> {
    let (top, height) = search_selected_row_y_range(slices, show_headers, left_pane_w, flat)?;
    super::state::search_scroll_target_for_row(top, height, viewport_h, current_top)
}

/// 估算分组结果自然高度（用于整框高度预算；与渲染使用同一组行高/网格常量）。
pub fn estimate_search_groups_height(
    slices: &[PanelGroupRows],
    show_headers: bool,
    left_pane_w: f32,
) -> f32 {
    let mut h = frame::SEARCH_RESULT_LIST_PAD_TOP + frame::SEARCH_RESULT_LIST_PAD_BOTTOM;
    let mut first_header = true;
    for group in slices {
        if show_headers {
            h += if first_header {
                frame::SEARCH_RESULT_GROUP_HEADER_FIRST_H
            } else {
                frame::SEARCH_RESULT_GROUP_HEADER_H
            };
            first_header = false;
        }
        if group.kind == PanelType::Image {
            let rows = group.rows.len().div_ceil(GRID_COLS);
            let (_, tile_h) =
                image_grid_tile_size((left_pane_w - frame::SEARCH_RESULT_LIST_PAD_X * 2.0).max(180.0));
            h += GRID_PAD_TOP
                + rows as f32 * tile_h
                + rows.saturating_sub(1) as f32 * GRID_GAP
                + GRID_PAD_BOTTOM;
        } else {
            h += group.rows.len() as f32 * frame::SEARCH_RESULT_ROW_H;
        }
    }
    h
}

impl AppView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_search_grouped_results(
        &mut self,
        p: &crate::palette::Palette,
        window: &Window,
        base_style: &TextStyle,
        query: &str,
        left_pane_w: f32,
        slices: &[PanelGroupRows],
        show_headers: bool,
        selected: usize,
        multi_mode: bool,
        checked_ids: &[String],
        title_hits: &[ItemSummary],
        body_hits: &[BodyHit],
        annotation_hits: &[AnnotationHit],
        folder_hits: &[FolderHit],
        text_color: Hsla,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> Div {
        let thumb_paths: Vec<Option<PathBuf>> = title_hits
            .iter()
            .map(|item| match item.kind {
                ItemKind::Image => {
                    if item.origin.is_some() {
                        self.external_thumb_for(item, 256)
                    } else {
                        self.thumb_for(&item.id, 256)
                    }
                }
                ItemKind::Article => self.thumb_for(&item.id, 256),
                _ => None,
            })
            .collect();
        let body_thumbs: Vec<Option<PathBuf>> = body_hits
            .iter()
            .map(|hit| self.thumb_for(&hit.id, 256))
            .collect();
        let mut list = v_flex()
            .w_full()
            .px(px(frame::SEARCH_RESULT_LIST_PAD_X))
            .pt(px(frame::SEARCH_RESULT_LIST_PAD_TOP))
            .pb(px(frame::SEARCH_RESULT_LIST_PAD_BOTTOM));
        let mut flat = 0usize;
        let mut first_header = true;
        for group in slices {
            if show_headers {
                list = list.child(self.render_group_header(
                    p,
                    group.kind,
                    group.count,
                    group.truncated,
                    first_header,
                    cx,
                ));
                first_header = false;
            }
            if group.kind == PanelType::Image {
                let tiles: Vec<(usize, usize)> = group
                    .rows
                    .iter()
                    .enumerate()
                    .filter_map(|(offset, row)| match row {
                        PanelRowRef::Title(ix) => Some((*ix, flat + offset)),
                        _ => None,
                    })
                    .collect();
                let grid_w = (left_pane_w - frame::SEARCH_RESULT_LIST_PAD_X * 2.0).max(180.0);
                list = list.child(self.render_search_image_grid(
                    p,
                    grid_w,
                    title_hits,
                    &thumb_paths,
                    &tiles,
                    selected,
                    multi_mode,
                    checked_ids,
                    cx,
                ));
                flat += group.rows.len();
                continue;
            }
            for row in &group.rows {
                let key = format!("sp:row:{flat}");
                let hover = self.hover_value(&key);
                let row_el = match row {
                    PanelRowRef::Title(ix) => {
                        let item = &title_hits[*ix];
                        item_row(
                            p,
                            window,
                            base_style,
                            left_pane_w,
                            &key,
                            item,
                            thumb_paths.get(*ix).and_then(|p| p.as_deref()),
                            query,
                            selected == flat,
                            hover,
                            text_color,
                            accent,
                        )
                    }
                    PanelRowRef::Body(ix) => {
                        let hit = &body_hits[*ix];
                        body_row(
                            p,
                            window,
                            base_style,
                            left_pane_w,
                            &key,
                            hit,
                            body_thumbs.get(*ix).and_then(|p| p.as_deref()),
                            query,
                            selected == flat,
                            hover,
                            text_color,
                            accent,
                        )
                    }
                    PanelRowRef::Annotation(ix) => {
                        let hit = &annotation_hits[*ix];
                        annotation_row(
                            p,
                            window,
                            base_style,
                            left_pane_w,
                            &key,
                            hit,
                            query,
                            selected == flat,
                            hover,
                            text_color,
                            accent,
                        )
                    }
                    PanelRowRef::Folder(ix) => {
                        let hit = &folder_hits[*ix];
                        folder_row(
                            p,
                            window,
                            base_style,
                            left_pane_w,
                            &key,
                            hit,
                            query,
                            selected == flat,
                            hover,
                            text_color,
                            accent,
                        )
                    }
                };
                let row_el = row_el.on_hover(cx.listener({
                    let key = key.clone();
                    move |this, hovered: &bool, _, cx| {
                        this.set_hover_target(&key, if *hovered { 1. } else { 0. });
                        cx.notify();
                    }
                }));
                let row_el = row_el.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    this.handle_search_row_click(flat, ev.click_count(), window, cx);
                }));
                list = list.child(row_el);
                flat += 1;
            }
        }
        list
    }

    fn render_group_header(
        &self,
        p: &crate::palette::Palette,
        kind: PanelType,
        count: usize,
        truncated: bool,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut header = h_flex()
            .w_full()
            .px(px(8.))
            .pt(px(if first { 5. } else { 11. }))
            .pb(px(6.))
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .line_height(relative(1.5))
            .text_color(p.text_tertiary)
            .child(kind.label().to_string())
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.text_tertiary)
                    .child(count.to_string()),
            )
            .child(div().flex_1());
        if truncated {
            let key = format!("sp:view-all:{:?}", kind);
            let hover = self.hover_value(&key);
            header = header.child(
                h_flex()
                    .id(key)
                    .gap(px(1.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(mix(p.text_tertiary, p.text, hover))
                    .hover(|h| h.text_color(p.text))
                    .child(crate::i18n::t("查看全部"))
                    .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary))
                    .on_hover(cx.listener({
                        let key = format!("sp:view-all:{:?}", kind);
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_search_panel_type(kind, cx);
                    })),
            );
        }
        header
    }
}

/// 结果行的共同外壳：50×42 媒体 / 42×42 文档图标 + 两行文字 + 右侧来源标记。
fn result_row(p: &crate::palette::Palette, id: &str, selected: bool, hover: f32) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .w_full()
        .px(px(frame::SEARCH_RESULT_ROW_PAD_X))
        .py(px(frame::SEARCH_RESULT_ROW_PAD_Y))
        .gap(px(frame::SEARCH_RESULT_ROW_GAP))
        .items_center()
        .rounded(px(RESULT_ROW_RADIUS))
        .bg(if selected { p.active } else { alpha_mul(p.hover, hover) })
        .cursor_pointer()
}

fn result_thumb_box(
    p: &crate::palette::Palette,
    placeholder_hex: Option<&str>,
    path: Option<&Path>,
) -> Div {
    let placeholder = placeholder_hex
        .map(crate::palette::hex_to_hsla)
        .unwrap_or(p.subtle);
    let mut thumb = div()
        .w(px(frame::SEARCH_RESULT_THUMB_W))
        .h(px(frame::SEARCH_RESULT_ROW_CONTENT_H))
        .flex_shrink_0()
        .rounded(px(RESULT_ICON_RADIUS))
        .border_1()
        .border_color(p.divider)
        .overflow_hidden()
        .bg(placeholder);
    if let Some(path) = path {
        thumb = thumb.child(
            crate::ui::widgets::asset_img(path)
                .size_full()
                .rounded(px(inner_border_radius(RESULT_ICON_RADIUS, 1.0)))
                .object_fit(ObjectFit::Cover),
        );
    }
    thumb
}

fn result_thumb(p: &crate::palette::Palette, item: &ItemSummary, path: Option<&Path>) -> Div {
    result_thumb_box(p, item.palette.first().map(String::as_str), path)
}

/// 图片始终按媒体槽渲染；文章只有在真实缩略图就绪后才替换通用文档图标。
fn item_row_uses_thumb(item: &ItemSummary, thumb: Option<&Path>) -> bool {
    item_row_uses_thumb_kind(item.kind, thumb.is_some())
}

pub(super) fn item_row_uses_thumb_kind(kind: ItemKind, has_thumb: bool) -> bool {
    kind == ItemKind::Image || (kind == ItemKind::Article && has_thumb)
}

fn body_row_uses_thumb(thumb: Option<&Path>) -> bool {
    thumb.is_some()
}

fn highlighted_single_line(
    text: &str,
    query: &str,
    max_w: f32,
    style: &TextStyle,
    window: &Window,
    accent: Hsla,
    weight: FontWeight,
) -> StyledText {
    let display = ellipsize_to_width(text, max_w, |s| measure_line_width(window, style, s));
    let prefix_len = display.strip_suffix('…').map_or(display.len(), str::len);
    let highlights = clamp_highlight_spans(title_highlight_spans(&display, query), prefix_len)
        .into_iter()
        .map(|(b, e)| (b..e, HighlightStyle { color: Some(accent), font_weight: Some(weight), ..Default::default() }));
    StyledText::new(display).with_default_highlights(style, highlights)
}

#[allow(clippy::too_many_arguments)]
fn item_row(
    p: &crate::palette::Palette,
    window: &Window,
    base_style: &TextStyle,
    left_pane_w: f32,
    id: &str,
    item: &ItemSummary,
    thumb: Option<&Path>,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle { color: text_color, ..base_style.clone() };
    title_style.font_size = px(RESULT_TITLE_SIZE).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let mut subtitle_style = TextStyle { color: p.text_tertiary, ..base_style.clone() };
    subtitle_style.font_size = px(RESULT_SUBTITLE_SIZE).into();
    let subtitle_text = single_line_text(&item_subtitle(item)).into_owned();
    let has_subtitle = !subtitle_text.is_empty();
    let marker = single_line_text(&item_source_marker(item)).into_owned();
    let mut marker_style = base_style.clone();
    marker_style.font_size = px(RESULT_MARKER_SIZE).into();
    let marker_w = measure_line_width(window, &marker_style, &marker) + if selected { 16.0 } else { 0.0 };
    let shows_thumb = item_row_uses_thumb(item, thumb);
    let media_w = if shows_thumb {
        frame::SEARCH_RESULT_THUMB_W
    } else {
        frame::SEARCH_RESULT_ROW_CONTENT_H
    };
    let text_max_w = frame::search_result_text_max_width(left_pane_w, media_w, marker_w);
    let title = highlighted_single_line(
        &item.title, query, text_max_w, &title_style, window, accent, FontWeight::SEMIBOLD,
    );
    let subtitle = highlighted_single_line(
        &subtitle_text, query, text_max_w, &subtitle_style, window, accent, FontWeight::MEDIUM,
    );
    let media = if shows_thumb {
        result_thumb(p, item, thumb)
    } else {
        result_doc_icon(p, item.kind)
    };
    result_row(p, id, selected, hover)
        .child(media)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(RESULT_TITLE_LH / RESULT_TITLE_SIZE))
                        .child(title),
                )
                .when(has_subtitle, |d| {
                    d.child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .line_height(relative(RESULT_SUBTITLE_LH / RESULT_SUBTITLE_SIZE))
                            .child(subtitle),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(5.))
                .items_center()
                .child(div().text_size(px(RESULT_MARKER_SIZE)).text_color(p.text_tertiary).child(marker))
                .when(selected, |d| d.child(icon_el(IconName::CornerDownLeft, 11., p.text_tertiary))),
        )
}

#[allow(clippy::too_many_arguments)]
fn body_row(
    p: &crate::palette::Palette,
    window: &Window,
    base_style: &TextStyle,
    left_pane_w: f32,
    id: &str,
    hit: &BodyHit,
    thumb: Option<&Path>,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle { color: text_color, ..base_style.clone() };
    title_style.font_size = px(RESULT_TITLE_SIZE).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let media_w = if body_row_uses_thumb(thumb) {
        frame::SEARCH_RESULT_THUMB_W
    } else {
        frame::SEARCH_RESULT_ROW_CONTENT_H
    };
    let text_max_w = frame::search_result_text_max_width(left_pane_w, media_w, 24.0);
    let title = highlighted_single_line(
        &hit.title, query, text_max_w, &title_style, window, accent, FontWeight::SEMIBOLD,
    );
    let (raw_snippet, raw_spans) = split_snippet(&hit.snippet);
    let mut snippet_style = TextStyle { color: p.text_tertiary, ..base_style.clone() };
    snippet_style.font_size = px(RESULT_SUBTITLE_SIZE).into();
    let display_snippet = ellipsize_to_width(&raw_snippet, text_max_w, |s| measure_line_width(window, &snippet_style, s));
    let s_prefix = display_snippet.strip_suffix('…').map_or(display_snippet.len(), str::len);
    let snippet_highlights = clamp_highlight_spans(raw_spans, s_prefix)
        .into_iter()
        .map(|(b, e)| (b..e, HighlightStyle { color: Some(accent), font_weight: Some(FontWeight::MEDIUM), ..Default::default() }));
    let snippet = StyledText::new(display_snippet).with_default_highlights(&snippet_style, snippet_highlights);
    let media = if body_row_uses_thumb(thumb) {
        result_thumb_box(p, None, thumb)
    } else {
        result_doc_icon(p, ItemKind::Article)
    };
    result_row(p, id, selected, hover)
        .child(media)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(RESULT_TITLE_LH / RESULT_TITLE_SIZE))
                        .child(title),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(RESULT_SUBTITLE_LH / RESULT_SUBTITLE_SIZE))
                        .child(snippet),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(RESULT_MARKER_SIZE))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("剪藏")),
        )
}

#[allow(clippy::too_many_arguments)]
fn annotation_row(
    p: &crate::palette::Palette,
    window: &Window,
    base_style: &TextStyle,
    left_pane_w: f32,
    id: &str,
    hit: &AnnotationHit,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle { color: text_color, ..base_style.clone() };
    title_style.font_size = px(RESULT_TITLE_SIZE).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let mut subtitle_style = TextStyle { color: p.text_tertiary, ..base_style.clone() };
    subtitle_style.font_size = px(RESULT_SUBTITLE_SIZE).into();
    let mut marker_style = base_style.clone();
    marker_style.font_size = px(RESULT_MARKER_SIZE).into();
    let quote = single_line_text(hit.quote.trim()).into_owned();
    let note = single_line_text(hit.note.trim()).into_owned();
    let item_title = single_line_text(&hit.item_title).into_owned();
    let title_text = if !note.is_empty() {
        note.clone()
    } else if !quote.is_empty() {
        quote.clone()
    } else {
        item_title.clone()
    };
    let subtitle_text = if !note.is_empty() && !quote.is_empty() {
        format!("{} · {}", quote, item_title)
    } else {
        item_title.clone()
    };
    let marker = crate::i18n::t("批注").to_string();
    let marker_w = measure_line_width(window, &marker_style, &marker)
        + if selected { 16.0 } else { 0.0 };
    let text_max_w = frame::search_result_text_max_width(
        left_pane_w,
        frame::SEARCH_RESULT_ROW_CONTENT_H,
        marker_w,
    );
    let title = highlighted_single_line(
        &title_text,
        query,
        text_max_w,
        &title_style,
        window,
        accent,
        FontWeight::SEMIBOLD,
    );
    let subtitle = highlighted_single_line(
        &subtitle_text,
        query,
        text_max_w,
        &subtitle_style,
        window,
        accent,
        FontWeight::MEDIUM,
    );
    result_row(p, id, selected, hover)
        .child(result_icon_box(p, IconName::Highlighter))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(two_line_title(p, title, RESULT_TITLE_LH / RESULT_TITLE_SIZE))
                .child(two_line_title(p, subtitle, RESULT_SUBTITLE_LH / RESULT_SUBTITLE_SIZE)),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(5.))
                .items_center()
                .child(div().text_size(px(RESULT_MARKER_SIZE)).text_color(p.text_tertiary).child(marker))
                .when(selected, |d| d.child(icon_el(IconName::CornerDownLeft, 11., p.text_tertiary))),
        )
}

#[allow(clippy::too_many_arguments)]
fn folder_row(
    p: &crate::palette::Palette,
    window: &Window,
    base_style: &TextStyle,
    left_pane_w: f32,
    id: &str,
    hit: &FolderHit,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle { color: text_color, ..base_style.clone() };
    title_style.font_size = px(RESULT_TITLE_SIZE).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let mut subtitle_style = TextStyle { color: p.text_tertiary, ..base_style.clone() };
    subtitle_style.font_size = px(RESULT_SUBTITLE_SIZE).into();
    let mut marker_style = base_style.clone();
    marker_style.font_size = px(RESULT_MARKER_SIZE).into();
    let count = crate::i18n::tf(
        "{images} 张图片",
        &[("images", hit.item_count.to_string())],
    );
    let subtitle_text = if hit.path.trim().is_empty() {
        count
    } else {
        format!("{} · {}", hit.path.trim(), count)
    };
    let marker = crate::i18n::t("文件夹").to_string();
    let marker_w = measure_line_width(window, &marker_style, &marker)
        + if selected { 16.0 } else { 0.0 };
    let text_max_w = frame::search_result_text_max_width(
        left_pane_w,
        frame::SEARCH_RESULT_ROW_CONTENT_H,
        marker_w,
    );
    let title_text = single_line_text(&hit.name).into_owned();
    let title = highlighted_single_line(
        &title_text,
        query,
        text_max_w,
        &title_style,
        window,
        accent,
        FontWeight::SEMIBOLD,
    );
    let subtitle = highlighted_single_line(
        &subtitle_text,
        query,
        text_max_w,
        &subtitle_style,
        window,
        accent,
        FontWeight::MEDIUM,
    );
    result_row(p, id, selected, hover)
        .child(result_icon_box(p, IconName::Folder))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(two_line_title(p, title, RESULT_TITLE_LH / RESULT_TITLE_SIZE))
                .child(two_line_title(p, subtitle, RESULT_SUBTITLE_LH / RESULT_SUBTITLE_SIZE)),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(5.))
                .items_center()
                .child(div().text_size(px(RESULT_MARKER_SIZE)).text_color(p.text_tertiary).child(marker))
                .when(selected, |d| d.child(icon_el(IconName::CornerDownLeft, 11., p.text_tertiary))),
        )
}

fn two_line_title(p: &crate::palette::Palette, text: StyledText, line_ratio: f32) -> Div {
    let _ = p;
    div()
        .w_full()
        .min_w(px(0.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .line_height(relative(line_ratio))
        .child(text)
}
