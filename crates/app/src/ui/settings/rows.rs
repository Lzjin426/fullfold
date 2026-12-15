//! 设置页清爽列表原语：分组标签、单行设置项、轻量按钮与柔和内容面块。

use super::*;

/// 设置项之间的极淡分隔线（比全局 divider 更克制）。
pub(super) fn hairline(p: &Palette) -> Hsla {
    alpha_mul(p.divider, 0.62)
}

/// 极小低调分组标签（11px、弱文字色）。
pub(super) fn group_label(text: &str, p: &Palette) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_tertiary)
        .mb(px(4.))
        .child(text.to_string())
}

/// 清爽列表分组：一个低调标签 + 若干单行设置项。
pub(super) fn section(label: &str, p: &Palette, rows: Vec<Div>) -> Div {
    let mut col = v_flex().child(group_label(label, p));
    for row in rows {
        col = col.child(row);
    }
    col
}

/// 设置项左侧信息：标题 13px + 可选单行说明（11.5px，超长省略不溢出）。
pub(super) fn row_info(p: &Palette, title: impl Into<String>, desc: Option<String>) -> Div {
    row_info_lines(p, title, desc.into_iter())
}

/// 多行说明版本（如储存库路径 + 缓存明细），每行都在自身列内省略。
pub(super) fn row_info_lines(
    p: &Palette,
    title: impl Into<String>,
    descs: impl IntoIterator<Item = String>,
) -> Div {
    let mut info = v_flex()
        .flex_1()
        .min_w(px(0.))
        .gap(px(2.))
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .child(title.into()),
        );
    for desc in descs {
        info = info.child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(p.text_tertiary)
                .child(desc),
        );
    }
    info
}

fn row_control(ctl: impl IntoElement) -> Div {
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(8.))
        .child(ctl)
}

/// 单行设置项：左信息、右控件；非末行带极淡底线，末行收掉底部留白。
pub(super) fn setting_row_custom(
    p: &Palette,
    info: Div,
    ctl: impl IntoElement,
    last: bool,
) -> Div {
    let row = h_flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .py(px(11.))
        .child(info)
        .child(row_control(ctl));
    if last {
        row.pb(px(2.))
    } else {
        row.border_b_1().border_color(hairline(p))
    }
}

/// 顶部对齐单行设置项：控件展开（如下拉菜单）时左侧标签仍与首行控件对齐。
pub(super) fn setting_row_top_custom(
    p: &Palette,
    info: Div,
    ctl: impl IntoElement,
    last: bool,
) -> Div {
    let row = h_flex()
        .items_start()
        .justify_between()
        .gap(px(16.))
        .py(px(11.))
        .child(info)
        .child(row_control(ctl));
    if last {
        row.pb(px(2.))
    } else {
        row.border_b_1().border_color(hairline(p))
    }
}

/// 整行可点的设置项（开关类）。
pub(super) fn setting_row_clickable_custom(
    p: &Palette,
    id: &str,
    info: Div,
    ctl: impl IntoElement,
    last: bool,
) -> Stateful<Div> {
    let row = h_flex()
        .id(id.to_string())
        .cursor_pointer()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .py(px(11.))
        .child(info)
        .child(row_control(ctl));
    if last {
        row.pb(px(2.))
    } else {
        row.border_b_1().border_color(hairline(p))
    }
}

pub(super) fn setting_row(
    p: &Palette,
    title: impl Into<String>,
    desc: Option<String>,
    ctl: impl IntoElement,
    last: bool,
) -> Div {
    setting_row_custom(p, row_info(p, title, desc), ctl, last)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn setting_row_clickable(
    p: &Palette,
    id: &str,
    title: impl Into<String>,
    desc: Option<String>,
    ctl: impl IntoElement,
    last: bool,
) -> Stateful<Div> {
    setting_row_clickable_custom(p, id, row_info(p, title, desc), ctl, last)
}

/// 次要描边按钮（28 高 / 12px）。
pub(super) fn small_button(
    p: &Palette,
    id: &str,
    label: impl Into<String>,
    hover: f32,
) -> Stateful<Div> {
    text_button(p, id, TextButtonKind::Secondary, hover)
        .h(px(28.))
        .px(px(11.))
        .text_size(px(12.))
        .cursor_pointer()
        .child(label.into())
}

/// 轻量文字按钮（无底无边，悬停浮淡底）。
pub(super) fn ghost_button(
    p: &Palette,
    id: &str,
    label: impl Into<String>,
    hover: f32,
) -> Stateful<Div> {
    text_button(p, id, TextButtonKind::Ghost, hover)
        .h(px(28.))
        .px(px(10.))
        .text_size(px(12.))
        .cursor_pointer()
        .child(label.into())
}

/// 仅用于独立内容预览 / 配对码块的柔和无描边浅底面块。
pub(super) fn soft_surface(p: &Palette) -> Div {
    v_flex()
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(p.subtle)
        .p(px(14.))
}

/// 绿色成功文字色（浅色加深、深色提亮）。
pub(super) fn ok_text(p: &Palette) -> Hsla {
    if p.is_dark {
        hsla(142. / 360., 0.55, 0.56, 1.)
    } else {
        hsla(142. / 360., 0.65, 0.36, 1.)
    }
}

/// 警示文字色（旧版插件 / 快捷键冲突）。
pub(super) fn warn_text() -> Hsla {
    hsla(38. / 360., 0.85, 0.42, 1.)
}

/// 页脚安全/安心提示：一行弱文字，不加框。
pub(super) fn muted_note(p: &Palette, text: impl Into<String>) -> Div {
    div()
        .text_size(px(11.))
        .line_height(relative(1.5))
        .text_color(p.text_tertiary)
        .child(text.into())
}

