//! 空态的紧凑档（弹层 / 下拉 / 侧栏列表内）：共享字号、行高与色阶层级；
//! 页面级几何与图示底框仍以 `empty_state.rs` 为唯一真相源。

use crate::palette::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::*;

pub(crate) const COMPACT_EMPTY_TITLE_SIZE: f32 = 13.0;
pub(crate) const COMPACT_EMPTY_DESC_SIZE: f32 = 12.0;
pub(crate) const COMPACT_EMPTY_GAP: f32 = 4.0;
pub(crate) const COMPACT_EMPTY_LINE_HEIGHT: f32 = 1.45;
const COMPACT_EMPTY_GLYPH_SCALE: f32 = 0.74;

/// 紧凑档主标题：13px / medium，颜色由调用方按表面层级传入。
pub(crate) fn empty_compact_title(text: String, color: Hsla) -> Div {
    div()
        .text_size(px(COMPACT_EMPTY_TITLE_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.35))
        .text_color(color)
        .child(text)
}

/// 紧凑档说明 / 单行提示：12px / 1.45 行高，颜色由调用方按表面层级传入。
pub(crate) fn empty_compact_hint(text: String, color: Hsla) -> Div {
    div()
        .max_w(px(360.))
        .text_size(px(COMPACT_EMPTY_DESC_SIZE))
        .line_height(relative(COMPACT_EMPTY_LINE_HEIGHT))
        .text_color(color)
        .child(text)
}

/// 紧凑档图示：复用页面级柔和圆角底框配方，按 Card 档缩放。
pub(crate) fn empty_compact_glyph(name: IconName, p: &Palette) -> Div {
    super::icon_glyph(name, p, COMPACT_EMPTY_GLYPH_SCALE, false)
}

/// 紧凑档自定义品牌图示：同底框配色与圆角，不引入私有描边。
pub(crate) fn empty_compact_glyph_custom(icon: AnyElement, p: &Palette) -> Div {
    let scale = COMPACT_EMPTY_GLYPH_SCALE;
    div()
        .relative()
        .w(px(super::PAGE_EMPTY_GLYPH_BOX * scale))
        .h(px(super::PAGE_EMPTY_GLYPH_BOX * scale))
        .rounded(px(14. * scale))
        .bg(crate::palette::alpha_mul(p.text_tertiary, 0.08))
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
}

/// 紧凑档空态块：可选图示 + 主标题 + 说明，统一间距与色阶。
pub(crate) fn empty_compact_state(
    p: &Palette,
    glyph: Option<Div>,
    title: Option<String>,
    description: Option<String>,
) -> Div {
    let gap = if glyph.is_some() {
        8.0
    } else {
        COMPACT_EMPTY_GAP
    };
    let mut col = v_flex().items_center().gap(px(gap));
    if let Some(glyph) = glyph {
        col = col.child(glyph);
    }
    if let Some(title) = title {
        col = col.child(empty_compact_title(title, p.text_secondary));
    }
    if let Some(description) = description {
        col = col.child(empty_compact_hint(description, p.text_tertiary).text_center());
    }
    col
}
