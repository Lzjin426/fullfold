//! 页面级空态几何与主体：扣除顶部 header 后在内容区居中并统一上移，
//! 图示中心为固定锚点，文案在其下方展开（不改写图示基线）。

use super::{
    empty_page_text, PAGE_EMPTY_BTN_GAP, PAGE_EMPTY_GLYPH_BOX, PAGE_EMPTY_GLYPH_GAP,
    PAGE_EMPTY_LIFT,
};
use crate::palette::Palette;
use gpui_kit::*;

/// 页面级空态内容区（扣除顶部 header）：返回 `(顶边, 高度)`。
pub(crate) fn page_empty_content_rect(pane_h: f32, header_h: f32) -> (f32, f32) {
    let total = pane_h.max(0.0);
    let top = header_h.clamp(0.0, total);
    (top, total - top)
}

/// 已在内容区内的空态：图示中心相对内容区顶边的 Y（内容区中线再上移共享量）。
pub(crate) fn empty_region_glyph_center_y(region_h: f32) -> f32 {
    region_h.max(0.0) * 0.5 - PAGE_EMPTY_LIFT
}

/// 页面级空态图示中心 Y（相对栏顶）：扣除 header 后在内容区居中并统一上移。
pub(crate) fn page_empty_glyph_center_y(pane_h: f32, header_h: f32) -> f32 {
    let (top, region_h) = page_empty_content_rect(pane_h, header_h);
    top + empty_region_glyph_center_y(region_h)
}

/// 页面级空态主体：铺满容器，扣除顶部 header 后垂直居中并上移；图示中心为固定锚点，
/// 文案在其下方自然展开，不再反向影响图示基线。
pub(crate) fn empty_page_frame(header_h: f32, glyph_h: f32, glyph: Div, text: Div) -> Div {
    div()
        .absolute()
        .inset_0()
        .pt(px(header_h))
        .px(px(20.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .top(px(-PAGE_EMPTY_LIFT))
                .w_full()
                .h(px(glyph_h))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph)
                .child(
                    div()
                        .absolute()
                        .top(px(glyph_h + PAGE_EMPTY_GLYPH_GAP))
                        .left_0()
                        .right_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(text),
                ),
        )
}

/// 页面级空态（单色 / 告警图示）：标题 + 说明 + 可选按钮，共用同一底框与基线。
pub(crate) fn empty_page_state(
    p: &Palette,
    header_h: f32,
    glyph: Div,
    title: String,
    description: String,
    title_color: Hsla,
    action: Option<AnyElement>,
) -> Div {
    let mut text = empty_page_text(p, title, description, title_color);
    if let Some(action) = action {
        text = text.child(div().h(px(PAGE_EMPTY_BTN_GAP))).child(action);
    }
    empty_page_frame(header_h, PAGE_EMPTY_GLYPH_BOX, glyph, text)
}

/// 位于 flow 布局顶栏下方的内容区：以 flex_1 占满剩余高度并渲染页面级空态。
pub(crate) fn empty_page_fill(
    p: &Palette,
    glyph: Div,
    title: String,
    description: String,
    title_color: Hsla,
    action: Option<AnyElement>,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(empty_page_state(
            p,
            0.0,
            glyph,
            title,
            description,
            title_color,
            action,
        ))
}

