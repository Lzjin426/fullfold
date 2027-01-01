//! 设置行与共享控件。
use super::style::SettingsStyle;
use super::*;
use crate::palette::{alpha_mul, mix, transparent};

/// 设置页行尾交互控件统一视觉高度（按钮 / 下拉触发器 / 分段槽总高 / 单行输入框）。
pub(crate) const CONTROL_H: f32 = 28.0;
/// 按钮、下拉触发器与单行输入框统一圆角。
pub(crate) const CONTROL_RADIUS: f32 = crate::palette::RADIUS_CONTROL;
/// 行尾交互控件统一字号。
pub(crate) const CONTROL_FONT_SIZE: f32 = crate::ui::metrics::TEXT_CAPTION;
/// 分段槽外圆角。
pub(crate) const SEG_RADIUS: f32 = 9.0;
/// 分段槽内边距（上下各 3px + 滑块 24px = 总高 30px）。
pub(crate) const SEG_PAD: f32 = 3.0;
/// 分段槽内部滑块高度。
pub(crate) const SEG_THUMB_H: f32 = 24.0;
/// 分段槽内部滑块圆角：由外圆角与内边距按同心规则派生（9 − 3 = 6）。
pub(crate) const SEG_THUMB_RADIUS: f32 =
    crate::palette::concentric_radius(SEG_RADIUS, SEG_PAD);
/// 设置页普通单行最小高度（紧凑节奏，约 40px）。
pub(crate) const ROW_MIN_H: f32 = 41.0;
/// 设置页分组之间纵向间距（18px）。
pub(crate) const SECTION_GAP: f32 = 18.0;

/// 只绘制已知的完成比例；调用方决定无总量时的状态文案。
pub(super) fn settings_progress_bar(track: Hsla, fill: Hsla, fraction: f32) -> Div {
    const HEIGHT: f32 = 3.;
    const RADIUS: f32 = 2.;
    h_flex()
        .w_full()
        .h(px(HEIGHT))
        .rounded(px(RADIUS))
        .bg(track)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0., 1.)))
                .rounded(px(RADIUS))
                .bg(fill),
        )
}

/// 设置页控件宽度分档（单一真相源，杜绝各子页手写散落宽度）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ControlWidth {
    /// 贴合内容自动宽：短操作按钮、贴字下拉框、分段切换。
    Auto,
    /// `124px`：需要固定紧凑宽度的下拉/输入（预留分档）。
    #[allow(dead_code)]
    Compact,
    /// `176px`：中等选项下拉或短输入（预留分档）。
    #[allow(dead_code)]
    Medium,
    /// `236px`：代理地址/路径/筛选类较长输入。
    Wide,
}

impl ControlWidth {
    pub(crate) const fn px_value(self) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Compact => Some(124.0),
            Self::Medium => Some(176.0),
            Self::Wide => Some(236.0),
        }
    }

    pub(super) fn apply(self, el: Div) -> Div {
        match self.px_value() {
            Some(w) => el.w(px(w)),
            None => el,
        }
    }
}

/// 分组标题：中性次文字 12px 中粗，紧贴卡片正上方 5px。
pub(super) fn group_label(text: &str, s: &SettingsStyle) -> Div {
    div()
        .pl(px(3.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.text2)
        .child(text.to_string())
}

/// 13px 圆角、纯白 / 炭灰卡片的整组面块：设置内无阴影。
pub(crate) fn group_surface(s: &SettingsStyle) -> Div {
    v_flex()
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(s.group_bg)
        .shadow(s.group_shadow.clone())
        .px(px(s.group_padding.0))
        .py(px(s.group_padding.1))
}

/// 设置行采用独立图标，保留应用自身标志。
pub(crate) fn app_tile(s: &SettingsStyle, icon: IconName) -> Div {
    div().flex_shrink_0().child(icon_el(icon, 17., s.text2))
}

pub(crate) fn app_row_info_icon(
    s: &SettingsStyle,
    icon: IconName,
    title: impl Into<String>,
    descs: impl IntoIterator<Item = String>,
) -> Div {
    app_row_info(s, app_tile(s, icon), title, descs)
}

pub(super) fn app_row_info(
    s: &SettingsStyle,
    icon: impl IntoElement,
    title: impl Into<String>,
    descs: impl IntoIterator<Item = String>,
) -> Div {
    let mut col = v_flex().flex_1().min_w(px(0.)).gap(px(1.)).child(
        div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(s.text_strong)
            .child(title.into()),
    );
    for desc in descs {
        // 说明文字允许完整折行显示，绝不半行截断或被右侧开关压住；行高随内容自适应。
        col = col.child(
            div()
                .w_full()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(11.5))
                .line_height(relative(1.36))
                .text_color(s.text2)
                .child(desc),
        );
    }
    h_flex()
        .flex_1()
        .min_w(px(0.))
        .items_center()
        .gap(px(11.))
        .child(icon)
        .child(col)
}

/// 带 6px 状态点的短状态文案（连接状态 / 可用性）。
pub(crate) fn status_dot_label(s: &SettingsStyle, label: impl Into<String>, ok: bool) -> Div {
    h_flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .w(px(6.))
                .h(px(6.))
                .flex_shrink_0()
                .rounded(px(3.))
                .bg(if ok { s.ok_dot } else { s.text3 }),
        )
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if ok { s.text2 } else { s.text3 })
                .child(label.into()),
        )
}

/// 设置分组：次文字标题 + 卡片面块；组内各行以极淡 1px 线隔开，行内左右留白由卡片统一提供。
pub(crate) fn section(label: &str, s: &SettingsStyle, rows: Vec<Div>) -> Div {
    v_flex().gap(px(5.)).child(group_label(label, s)).child(group_rows(s, rows))
}

pub(super) fn group_rows(s: &SettingsStyle, rows: Vec<Div>) -> Div {
    let mut surface = group_surface(s);
    let mut iter = rows.into_iter();
    if let Some(first) = iter.next() {
        surface = surface.child(first);
        for row in iter {
            surface = surface
                .child(div().flex_shrink_0().h(px(1.)).bg(s.divider))
                .child(row);
        }
    }
    surface
}

/// 设置项左侧信息：标题 13px + 可选单行说明（11.5px，超长省略不溢出）。
pub(crate) fn row_info(s: &SettingsStyle, title: impl Into<String>, desc: Option<String>) -> Div {
    row_info_lines(s, title, desc.into_iter())
}

/// 多行说明版本（如储存库路径 + 缓存明细），每行都在自身列内省略。
pub(crate) fn row_info_lines(
    s: &SettingsStyle,
    title: impl Into<String>,
    descs: impl IntoIterator<Item = String>,
) -> Div {
    let mut info = v_flex().flex_1().min_w(px(0.)).gap(px(1.)).child(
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
        // 说明文字允许完整折行显示，绝不半行截断或被右侧控件压住；行高随内容自适应。
        info = info.child(
            div()
                .w_full()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(11.5))
                .line_height(relative(1.36))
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
/// 左侧说明容器强制 `flex_1 + min_w_0`（父级同约束），右侧控件 `flex_shrink_0`，避免开关压字。
pub(super) fn setting_row_custom(_s: &SettingsStyle, info: Div, ctl: impl IntoElement) -> Div {
    h_flex()
        .relative()
        .w_full()
        .min_w(px(0.))
        .items_center()
        .justify_between()
        .gap(px(9.))
        .min_h(px(ROW_MIN_H))
        .py(px(9.))
        .child(info.flex_1().min_w(px(0.)))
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
        .w_full()
        .min_w(px(0.))
        .cursor_pointer()
        .items_center()
        .justify_between()
        .gap(px(9.))
        .min_h(px(ROW_MIN_H))
        .py(px(9.))
        .child(info.flex_1().min_w(px(0.)))
        .child(row_control(ctl))
}

pub(crate) fn setting_row(
    s: &SettingsStyle,
    title: impl Into<String>,
    desc: Option<String>,
    ctl: impl IntoElement,
) -> Div {
    setting_row_custom(s, row_info(s, title, desc), ctl)
}

pub(crate) fn setting_row_clickable(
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
pub(crate) enum SettingsButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// 设置行沿用通用按钮外壳，使用紧凑尺寸。
/// 次按钮白底/暗灰底轻描边，主按钮纯墨黑（暗色纯白），悬停仅微调描边与文字。
pub(crate) fn button_shell(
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
        SettingsButtonKind::Danger => (
            if enabled {
                mix(s.danger, s.danger_hover, h)
            } else {
                alpha_mul(s.danger, 0.25)
            },
            if enabled { white() } else { s.text3 },
            None,
        ),
    };
    let mut btn = crate::ui::widgets::button_surface(
        id,
        s.is_dark,
        !matches!(kind, SettingsButtonKind::Ghost),
        enabled,
    )
    .h(px(CONTROL_H))
    .px(px(11.))
    .rounded(px(CONTROL_RADIUS))
    .text_size(px(CONTROL_FONT_SIZE))
    .bg(bg)
    .text_color(fg);
    if let Some(border) = border {
        btn = btn.border_1().border_color(border);
    }
    btn.when(!enabled, |d| d.opacity(0.65))
}

pub(crate) fn small_button(
    s: &SettingsStyle,
    id: &str,
    label: impl Into<String>,
    hover: f32,
) -> Stateful<Div> {
    button_shell(s, id, SettingsButtonKind::Secondary, hover, true).child(label.into())
}

pub(crate) fn ghost_button(
    s: &SettingsStyle,
    id: &str,
    label: impl Into<String>,
    hover: f32,
) -> Stateful<Div> {
    button_shell(s, id, SettingsButtonKind::Ghost, hover, true).child(label.into())
}

/// 单行输入外壳：统一 28px 高、`CONTROL_RADIUS` 圆角、12.5px 字号与宽度分档。
pub(crate) fn input_shell(s: &SettingsStyle, width: ControlWidth) -> Div {
    width.apply(
        h_flex()
            .h(px(CONTROL_H))
            .px(px(10.))
            .gap(px(6.))
            .rounded(px(CONTROL_RADIUS))
            .bg(s.control_bg)
            .border_1()
            .border_color(s.border_soft)
            .items_center()
            .text_size(px(CONTROL_FONT_SIZE)),
    )
}

/// 贴字下拉触发器（28px 高 / `CONTROL_RADIUS` 圆角 / 12.5px 字号，文字与箭头间隔 6px，无多余中间留白）。
pub(crate) fn select_trigger(
    s: &SettingsStyle,
    id: &str,
    label: impl Into<String>,
    hover: f32,
) -> Stateful<Div> {
    crate::ui::select::select_box(s, id, true, hover)
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(CONTROL_FONT_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text_strong)
                .child(label.into()),
        )
        .child(icon_el(IconName::ChevronDown, 12., s.text3))
}

/// 统一下拉选项行（28px 高 / 12.5px 字号，选项单行自适应撑宽，选中项右侧带勾）。
pub(crate) fn select_option_row(
    s: &SettingsStyle,
    key: &str,
    label: impl Into<String>,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    crate::ui::select::select_menu_row(s, key, active, hover)
        .cursor_pointer()
        .text_size(px(CONTROL_FONT_SIZE))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active { s.text_strong } else { s.text })
        .child(div().flex_1().whitespace_nowrap().child(label.into()))
        .when(active, |d| {
            d.child(icon_el(IconName::Check, 12., s.text_strong))
        })
}

/// 统一悬浮下拉面板（脱离文档流 + deferred 顶层渲染，不推开下方设置行）。
pub(crate) fn select_popover(
    s: &SettingsStyle,
    rows: impl IntoIterator<Item = Stateful<Div>>,
) -> AnyElement {
    let mut panel = crate::ui::select::select_menu_panel(s);
    for row in rows {
        panel = panel.child(row);
    }
    deferred(crate::ui::select::select_menu_overlay(s, panel))
        .with_priority(2)
        .into_any_element()
}

/// 中性分段槽：浅灰槽底 + `SEG_PAD` 内边距 + `SEG_RADIUS` 外圆角（内部 24px 滑块 → 总高 30px）。
pub(crate) fn neutral_seg(s: &SettingsStyle) -> Div {
    h_flex()
        .relative()
        .flex_shrink_0()
        .h(px(SEG_THUMB_H + SEG_PAD * 2.0))
        .items_center()
        .gap(px(2.))
        .p(px(SEG_PAD))
        .rounded(px(SEG_RADIUS))
        .bg(s.seg_bg)
}

/// 中性分段选项：高 24px / 同心滑块圆角 `SEG_THUMB_RADIUS` / 字号 12.5px；选中为白底微投影滑块。
pub(crate) fn neutral_seg_option(
    s: &SettingsStyle,
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    let h = hover.clamp(0., 1.);
    div()
        .id(key.into())
        .h(px(SEG_THUMB_H))
        .px(px(10.))
        .rounded(px(SEG_THUMB_RADIUS))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active { s.seg_active } else { transparent() })
        .when(active, |d| d.shadow(s.seg_thumb_shadow.clone()))
        .text_size(px(CONTROL_FONT_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active {
            s.text_strong
        } else {
            mix(s.text2, s.text_strong, h)
        })
        .child(label.into())
}

/// 单色墨黑开关（与导出弹窗 mono_switch 同源）：浅色墨黑配白点，暗色纯白配深点。
pub(crate) fn ink_switch(s: &SettingsStyle, on: bool) -> Div {
    crate::ui::widgets::ink_toggle(s.is_dark, on)
}

/// 数字步进器按钮（正文字号 ±）：无边框方钮，与 24px 分段滑块同高，悬停浮淡底。
pub(super) fn step_button(s: &SettingsStyle, key: &str, label: &str) -> Stateful<Div> {
    let hover_bg = s.hover;
    let hover_fg = s.text_strong;
    div()
        .id(key.to_string())
        .w(px(SEG_THUMB_H))
        .h(px(SEG_THUMB_H))
        .rounded(px(SEG_THUMB_RADIUS))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(CONTROL_FONT_SIZE))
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
pub(crate) fn muted_note(s: &SettingsStyle, text: impl Into<String>) -> Div {
    div()
        .text_size(px(11.5))
        .line_height(relative(1.5))
        .text_color(s.text2)
        .child(text.into())
}

#[cfg(test)]
#[path = "../../../tests/unit/settings_row_layout_tests.rs"]
mod settings_row_layout_tests;
