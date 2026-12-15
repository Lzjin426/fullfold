//! 筛选浮层「主色」区块：拼接快捷色带 + 按需展开的二维调色板。
//!
//! 收起态是一条 9 彩 + 白灰黑的连续色带；右侧彩虹小环原地展开
//! 饱和度 × 明度调色面、彩虹色相条与可编辑 `#RRGGBB` 色号输入。
//! 拖拽通过全窗口 `on_mouse_move` 驱动，矩形由 canvas prepaint 探针回填。

use super::filter_popup::section_head_with;
use super::filter_picker::PICKER_BODY_H;
use super::*;
use crate::palette::Palette;
use crate::state::nav_filter::FilterPickerState;

const RIBBON_H: f32 = 24.0;

/// 色块上的对勾颜色：浅色底用深墨，深色底用白。
fn check_fg(hex: &str) -> Hsla {
    let Some([r, g, b]) = crate::color_space::parse_hex(hex) else {
        return gpui_kit::white();
    };
    let luma = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
    if luma > 158.0 {
        hsla(0., 0., 0.12, 1.)
    } else {
        gpui_kit::white()
    }
}

/// 14px 彩虹小环：8 枚柔和色点围成一圈，中心留出面板底色形成环孔。
fn rainbow_ring(p: &Palette) -> Div {
    let mut ring = div().relative().w(px(14.)).h(px(14.)).flex_shrink_0();
    for i in 0..8 {
        let theta = i as f32 * std::f32::consts::TAU / 8.0;
        let x = 7.0 + 4.6 * theta.cos();
        let y = 7.0 - 4.6 * theta.sin();
        ring = ring.child(
            div()
                .absolute()
                .left(px(x - 2.0))
                .top(px(y - 2.0))
                .w(px(4.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(hsla(i as f32 / 8.0, 0.88, 0.56, 1.0)),
        );
    }
    ring.child(
        div()
            .absolute()
            .left(px(4.75))
            .top(px(4.75))
            .w(px(4.5))
            .h(px(4.5))
            .rounded(px(2.25))
            .bg(p.raised),
    )
}

/// 色带点击后的调色板同步：选中色带同步 HSV；取消且正是自定义色则忘掉它。
fn sync_picker_after_ribbon_toggle(
    picker: &mut FilterPickerState,
    hex: &str,
    selected: bool,
) {
    if selected {
        if let Some(hsv) = crate::color_space::hex_to_hsv(hex) {
            picker.hsv = Some(hsv);
        }
    } else if picker
        .custom_hex
        .as_deref()
        .map(|custom| custom.eq_ignore_ascii_case(hex))
        .unwrap_or(false)
    {
        picker.custom_hex = None;
    }
}

/// 顶部芯片条删除某色后，若它正是调色板自产色则一并忘掉；预设选中态不在此列。
pub(crate) fn forget_custom_color_if_removed(
    picker: &mut FilterPickerState,
    colors: &[String],
    hex: &str,
) {
    if colors
        .iter()
        .any(|color| color.eq_ignore_ascii_case(hex))
    {
        return;
    }
    if picker
        .custom_hex
        .as_deref()
        .map(|custom| custom.eq_ignore_ascii_case(hex))
        .unwrap_or(false)
    {
        picker.custom_hex = None;
    }
}

impl AppView {
    pub(crate) fn push_filter_color_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
    ) {
        menu.block();
        let meta = self.filter_color_meta();
        let mut right = h_flex().gap(px(5.)).items_center();
        if let Some(hex) = meta.1.clone() {
            right = right.child(
                div()
                    .w(px(9.))
                    .h(px(9.))
                    .rounded(px(4.5))
                    .bg(hex_to_hsla(&hex))
                    .border_1()
                    .border_color(p.card_border),
            );
        }
        right = right.child(
            div()
                .text_size(px(11.))
                .text_color(if meta.2 {
                    p.text_tertiary
                } else {
                    p.text_secondary
                })
                .child(meta.0),
        );
        menu.push(
            section_head_with(crate::i18n::t("主色"), right, p),
            menu_metrics::SECTION_H + metrics::SPACE_4,
        );

        let ribbon = self.render_color_ribbon(p, cx);
        menu.push(ribbon, RIBBON_H);

        if self.navigation.filter_picker.open {
            // 输入框在展开动作里（事件回调，拿到 window）惰性创建；
            // 渲染期只读，绝不在 draw 过程中新建实体。
            let body = self.render_color_picker(p, cx);
            menu.push(body, PICKER_BODY_H);
        }
    }

    /// `(文案, 色点色号, 是否淡显)`：悬停色名优先，其次已选色，无选显示「全部」。
    fn filter_color_meta(&self) -> (String, Option<String>, bool) {
        if let Some(name) = self.navigation.filter_picker.hover_name.as_ref() {
            return (name.clone(), None, false);
        }
        if self.navigation.conds.colors.is_empty() {
            return (crate::i18n::t("全部").to_string(), None, true);
        }
        let labels: Vec<String> = self
            .navigation
            .conds
            .colors
            .iter()
            .take(3)
            .map(|hex| color_filter_label(hex))
            .collect();
        (
            labels.join(" · "),
            self.navigation.conds.colors.first().cloned(),
            false,
        )
    }

    fn render_color_ribbon(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut chroma = h_flex()
            .h(px(RIBBON_H))
            .flex_grow(8.)
            .flex_basis(px(0.))
            .flex_shrink(0.)
            .rounded(px(7.))
            .border_1()
            .border_color(p.card_border);
        let mut neutral = h_flex()
            .h(px(RIBBON_H))
            .flex_grow(3.)
            .flex_basis(px(0.))
            .flex_shrink(0.)
            .rounded(px(7.))
            .border_1()
            .border_color(p.card_border);
        let total = POPUP_COLORS.len();
        for (ix, &(hex, name)) in POPUP_COLORS.iter().enumerate() {
            let is_chroma = ix < POPUP_CHROMA_COLORS;
            let first_in_group = if is_chroma {
                ix == 0
            } else {
                ix == POPUP_CHROMA_COLORS
            };
            let last_in_group = if is_chroma {
                ix + 1 == POPUP_CHROMA_COLORS
            } else {
                ix + 1 == total
            };
            let selected = self
                .navigation
                .conds
                .colors
                .iter()
                .any(|c| c.eq_ignore_ascii_case(hex));
            let key = format!("pop:color:{hex}");
            let hover = self.hover_value(&key);
            let key_hover = key.clone();
            let hover_name = crate::i18n::t(name).to_string();
            let hex_owned = hex.to_string();
            let mut seg = div()
                .id(key.clone())
                .flex_1()
                .h_full()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(mix(hex_to_hsla(hex), p.raised, hover * 0.16))
                .when(first_in_group, |d| d.rounded_l(px(6.)))
                .when(last_in_group, |d| d.rounded_r(px(6.)))
                .when(selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset(px(1.5))
                            .rounded(px(5.))
                            .border_1()
                            // 白色段用深色内框，其余用白框，避免选中环与底色融在一起。
                            .border_color(check_fg(hex)),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(IconName::Check, 10., check_fg(hex))),
                    )
                })
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key_hover, if *h { 1. } else { 0. });
                    if *h {
                        this.navigation.filter_picker.hover_name = Some(hover_name.clone());
                    } else if this.navigation.filter_picker.hover_name.as_deref()
                        == Some(hover_name.as_str())
                    {
                        this.navigation.filter_picker.hover_name = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let selected = this.navigation.conds.toggle_color(&hex_owned);
                    sync_picker_after_ribbon_toggle(
                        &mut this.navigation.filter_picker,
                        &hex_owned,
                        selected,
                    );
                    if selected && this.navigation.filter_picker.open {
                        this.sync_filter_hex_input(window, cx);
                    }
                    this.request_query(true);
                    this.hist_push();
                    cx.notify();
                }));
            if hex.eq_ignore_ascii_case("#F5F5F5") {
                // 纯白段靠极淡内描边与面板底色分开。
                seg = seg.border_1().border_color(alpha_mul(p.border, 0.5));
            }
            if is_chroma {
                chroma = chroma.child(seg);
            } else {
                neutral = neutral.child(seg);
            }
        }

        let wheel = self.render_picker_toggle(p, cx);
        h_flex()
            .w_full()
            .gap(px(5.))
            .items_center()
            .flex_shrink_0()
            .child(chroma)
            .child(neutral)
            .child(wheel)
    }

    fn render_picker_toggle(&mut self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = "pop:color:wheel";
        let hover = self.hover_value(key);
        let open = self.navigation.filter_picker.open;
        div()
            .id(key)
            .w(px(24.))
            .h(px(24.))
            .flex_shrink_0()
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if open {
                p.accent_soft
            } else {
                mix(p.subtle, p.hover, hover)
            })
            .border_1()
            .border_color(if open {
                alpha_mul(p.accent, 0.45)
            } else {
                p.border
            })
            .child(rainbow_ring(p))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_filter_picker(window, cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn check_mark_contrast_flips_on_light_swatches() {
        // 白 / 黄底用深墨勾，蓝 / 黑底用白勾。
        assert_eq!(check_fg("#F5F5F5"), hsla(0., 0., 0.12, 1.));
        assert_eq!(check_fg("#E5B516"), hsla(0., 0., 0.12, 1.));
        assert_eq!(check_fg("#2563EB"), gpui_kit::white());
        assert_eq!(check_fg("#1C1C1E"), gpui_kit::white());
    }

    #[::core::prelude::v1::test]
    fn ribbon_toggle_syncs_hsv_and_forgets_removed_custom() {
        let mut picker = FilterPickerState::default();
        sync_picker_after_ribbon_toggle(&mut picker, "#2563EB", true);
        assert_eq!(
            picker.hsv.map(|h| h.to_hex()),
            Some("#2563EB".to_string())
        );
        picker.custom_hex = Some("#2563EB".to_string());
        sync_picker_after_ribbon_toggle(&mut picker, "#2563EB", false);
        assert_eq!(picker.custom_hex, None, "取消自定义色应清空记忆");
    }
}
