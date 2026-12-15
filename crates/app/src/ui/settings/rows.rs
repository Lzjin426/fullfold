//! 设置页 oil-ui-pro 原语：深墨分组标题、无边框微明度整组面块、
//! 中性分段、墨黑开关与成对按钮（与统一导出弹窗同一视觉语言）。

use super::style::SettingsStyle;
use super::*;
use crate::palette::{alpha_mul, mix, transparent};

/// 分组标题：深墨/亮白半粗体 13px，紧贴面块正上方 8px。
pub(super) fn group_label(text: &str, s: &SettingsStyle) -> Div {
    div()
        .pl(px(2.))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(s.text_strong)
        .child(text.to_string())
}

/// 无边框、11px 大圆角、微明度平涂的整组面块。
pub(super) fn group_surface(s: &SettingsStyle) -> Div {
    v_flex()
        .rounded(px(11.))
        .bg(s.group_bg)
        .py(px(2.))
}

/// 设置分组：深墨标题 + 微明度整组面块；组内各行以左右内缩 14px 的极淡 1px 线隔开。
pub(super) fn section(label: &str, s: &SettingsStyle, rows: Vec<Div>) -> Div {
    let mut surface = group_surface(s);
    let mut iter = rows.into_iter();
    if let Some(first) = iter.next() {
        surface = surface.child(first);
        for row in iter {
            surface = surface
                .child(
                    div()
                        .flex_shrink_0()
                        .mx(px(14.))
                        .h(px(1.))
                        .bg(s.divider),
                )
                .child(row);
        }
    }
    v_flex().gap(px(8.)).child(group_label(label, s)).child(surface)
}

/// 设置项左侧信息：标题 13px + 可选单行说明（11.5px，超长省略不溢出）。
pub(super) fn row_info(s: &SettingsStyle, title: impl Into<String>, desc: Option<String>) -> Div {
    row_info_lines(s, title, desc.into_iter())
}

/// 多行说明版本（如储存库路径 + 缓存明细），每行都在自身列内省略。
pub(super) fn row_info_lines(
    s: &SettingsStyle,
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
                .text_color(s.text)
                .child(title.into()),
        );
    for desc in descs {
        info = info.child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(s.text2)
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

/// 单行设置项：左信息、右控件；分隔线由 `section` 在行间统一内缩插入。
pub(super) fn setting_row_custom(
    _s: &SettingsStyle,
    info: Div,
    ctl: impl IntoElement,
) -> Div {
    h_flex()
        .relative()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .min_h(px(46.))
        .px(px(14.))
        .py(px(9.))
        .child(info)
        .child(row_control(ctl))
}

/// 整行可点的设置项（开关类）。
pub(super) fn setting_row_clickable_custom(
    _s: &SettingsStyle,
    id: &str,
    info: Div,
    ctl: impl IntoElement,
) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .relative()
        .cursor_pointer()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .min_h(px(46.))
        .px(px(14.))
        .py(px(9.))
        .child(info)
        .child(row_control(ctl))
}

pub(super) fn setting_row(
    s: &SettingsStyle,
    title: impl Into<String>,
    desc: Option<String>,
    ctl: impl IntoElement,
) -> Div {
    setting_row_custom(s, row_info(s, title, desc), ctl)
}

pub(super) fn setting_row_clickable(
    s: &SettingsStyle,
    id: &str,
    title: impl Into<String>,
    desc: Option<String>,
    ctl: impl IntoElement,
) -> Stateful<Div> {
    setting_row_clickable_custom(s, id, row_info(s, title, desc), ctl)
}

/// 设置页按钮语义：纯墨黑主按钮、轻描边次按钮、无底轻量按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsButtonKind {
    Primary,
    Secondary,
    Ghost,
}

/// 设置页按钮外壳：高 30 / 左右 12 / 7.5px 圆角。
/// 次按钮白底/暗灰底轻描边，主按钮纯墨黑（暗色纯白），悬停仅微调描边与文字。
pub(super) fn button_shell(
    s: &SettingsStyle,
    id: &str,
    kind: SettingsButtonKind,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    let h = hover.clamp(0., 1.);
    let (bg, fg, border) = match kind {
        SettingsButtonKind::Primary => (
            if enabled {
                mix(s.ink, s.ink_hover, h)
            } else {
                alpha_mul(s.ink, 0.25)
            },
            if enabled { s.ink_fg } else { s.text3 },
            None,
        ),
        SettingsButtonKind::Secondary => (
            s.control_bg,
            mix(s.text, s.text_strong, if enabled { h } else { 0. }),
            Some(mix(
                s.border_soft,
                s.border_focus,
                if enabled { h } else { 0. },
            )),
        ),
        SettingsButtonKind::Ghost => (
            alpha_mul(s.hover, if enabled { h } else { 0. }),
            mix(s.text2, s.text_strong, if enabled { h } else { 0. }),
            None,
        ),
    };
    let mut btn = h_flex()
        .id(id.to_string())
        .relative()
        .h(px(30.))
        .px(px(12.))
        .rounded(px(7.5))
        .bg(bg)
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg);
    if let Some(border) = border {
        btn = btn.border_1().border_color(border);
    }
    if enabled { btn.cursor_pointer() } else { btn }
}

pub(super) fn small_button(
    s: &SettingsStyle,
    id: &str,
    label: impl Into<String>,
    hover: f32,
) -> Stateful<Div> {
    button_shell(s, id, SettingsButtonKind::Secondary, hover, true).child(label.into())
}

pub(super) fn ghost_button(
    s: &SettingsStyle,
    id: &str,
    label: impl Into<String>,
    hover: f32,
) -> Stateful<Div> {
    button_shell(s, id, SettingsButtonKind::Ghost, hover, true).child(label.into())
}

/// 中性分段槽：浅灰槽底 + 2.5px 内边距 + 8px 圆角。
pub(super) fn neutral_seg(s: &SettingsStyle) -> Div {
    h_flex()
        .relative()
        .flex_shrink_0()
        .items_center()
        .gap(px(2.))
        .p(px(2.5))
        .rounded(px(8.))
        .bg(s.seg_bg)
}

/// 中性分段选项：选中为白底微投影滑块 + 深色文字，未选中透明、悬停提亮文字。
pub(super) fn neutral_seg_option(
    s: &SettingsStyle,
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    let h = hover.clamp(0., 1.);
    div()
        .id(key.into())
        .h(px(26.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active { s.seg_active } else { transparent() })
        .when(active, |d| d.shadow(s.seg_thumb_shadow.clone()))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active {
            s.text_strong
        } else {
            mix(s.text2, s.text_strong, h)
        })
        .child(label.into())
}

/// 单色墨黑开关（与导出弹窗 mono_switch 同源）：浅色墨黑配白点，暗色纯白配深点。
pub(super) fn ink_switch(s: &SettingsStyle, on: bool) -> Div {
    div()
        .w(px(34.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded(px(crate::palette::RADIUS_PILL))
        .p(px(2.))
        .bg(if on { s.switch_on } else { s.switch_off })
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(s.switch_knob)
                .shadow(s.knob_shadow.clone()),
        )
}

/// 数字步进器按钮（正文字号 ±）：无边框方钮，悬停浮淡底。
pub(super) fn step_button(s: &SettingsStyle, key: &str, label: &str) -> Stateful<Div> {
    let hover_bg = s.hover;
    let hover_fg = s.text_strong;
    div()
        .id(key.to_string())
        .w(px(26.))
        .h(px(26.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.text2)
        .hover(move |d| d.bg(hover_bg).text_color(hover_fg))
        .child(label.to_string())
}

/// 成功文字色（浅色加深、深色提亮）。
pub(super) fn ok_text(s: &SettingsStyle) -> Hsla {
    s.ok_dot
}

/// 警示文字色（旧版插件 / 快捷键冲突）。
pub(super) fn warn_text(s: &SettingsStyle) -> Hsla {
    s.warn_text
}

/// 页脚安全/安心提示：一行弱文字，不加框。
pub(super) fn muted_note(s: &SettingsStyle, text: impl Into<String>) -> Div {
    div()
        .text_size(px(11.5))
        .line_height(relative(1.5))
        .text_color(s.text3)
        .child(text.into())
}
