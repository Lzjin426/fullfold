//! 筛选浮层「主色」区块：拼接快捷色带 + 按需展开的二维调色板。
//!
//! 收起态是一条 9 彩 + 白灰黑的连续色带；右侧彩虹小环原地展开
//! 饱和度 × 明度调色面、彩虹色相条与可编辑 `#RRGGBB` 色号输入。
//! 拖拽通过全窗口 `on_mouse_move` 驱动，矩形由 canvas prepaint 探针回填。

use super::filter_popup::section_head_with;
use super::*;
use crate::color_space::Hsv;
use crate::palette::{with_alpha, Palette, RADIUS_CONTROL};
use crate::state::nav_filter::FilterPickerDrag;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const RIBBON_H: f32 = 24.0;
const SV_PAD_H: f32 = 96.0;
const HUE_TRACK_H: f32 = 12.0;
const PICKER_GAP: f32 = 7.0;
const PICKER_TOP_GAP: f32 = 6.0;
const HEX_ROW_H: f32 = 26.0;
const PICKER_BODY_H: f32 =
    PICKER_TOP_GAP + SV_PAD_H + PICKER_GAP + HUE_TRACK_H + PICKER_GAP + HEX_ROW_H;
const QUERY_THROTTLE_MS: u64 = 90;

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

/// prepaint 矩形探针：把元素在窗口坐标里的 bounds 写进共享槽，供拖拽换算。
fn rect_probe_slot(slot: Rc<Cell<Option<[f32; 4]>>>) -> impl IntoElement {
    canvas(
        move |bounds, _window, _cx| {
            let next = [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ];
            if slot.get() != Some(next) {
                slot.set(Some(next));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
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
            section_head_with("主色", right, p),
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
            return ("全部".to_string(), None, true);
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
            let hover_name = name.to_string();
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
                            .border_color(with_alpha(0xFFFFFF, 0.92)),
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
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.navigation.conds.toggle_color(&hex_owned);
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

    fn render_color_picker(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let hsv = self.navigation.filter_picker.hsv();
        let hex = self.navigation.filter_picker.current_hex();
        let swatch = hex_to_hsla(&hex);

        let sv_cursor = div()
            .absolute()
            .left(relative(hsv.s))
            .top(relative(1.0 - hsv.v))
            .ml(px(-7.))
            .mt(px(-7.))
            .w(px(14.))
            .h(px(14.))
            .rounded(px(7.))
            .border_2()
            .border_color(gpui_kit::white())
            .shadow(vec![gpui_kit::BoxShadow {
                color: with_alpha(0x000000, 0.45),
                offset: point(px(0.), px(1.)),
                blur_radius: px(4.),
                spread_radius: px(0.),
                inset: false,
            }]);

        let inner_radius = px(inner_border_radius(RADIUS_CONTROL, 1.0));
        let sv_pad = div()
            .id("pop:color:sv")
            .relative()
            .h(px(SV_PAD_H))
            .w_full()
            .flex_shrink_0()
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(p.card_border)
            .bg(hsla(hsv.h.rem_euclid(360.) / 360., 1., 0.5, 1.))
            .cursor_crosshair()
            .child(
                div()
                    .absolute()
                    .inset(px(1.))
                    .rounded(inner_radius)
                    .bg(linear_gradient(
                        90.0,
                        linear_color_stop(with_alpha(0xFFFFFF, 1.0), 0.0),
                        linear_color_stop(with_alpha(0xFFFFFF, 0.0), 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .inset(px(1.))
                    .rounded(inner_radius)
                    .bg(linear_gradient(
                        0.0,
                        linear_color_stop(with_alpha(0x000000, 1.0), 0.0),
                        linear_color_stop(with_alpha(0x000000, 0.0), 1.0),
                    )),
            )
            .child(sv_cursor)
            .child(rect_probe_slot(
                self.navigation.filter_picker.sv_rect.clone(),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.filter_picker_begin_drag(FilterPickerDrag::Sv, ev.position, window, cx);
                }),
            );

        let hue_thumb = div()
            .absolute()
            .left(relative(hsv.h.rem_euclid(360.) / 360.))
            .top(relative(0.5))
            .ml(px(-7.))
            .mt(px(-7.))
            .w(px(14.))
            .h(px(14.))
            .rounded(px(7.))
            .bg(gpui_kit::white())
            .border_2()
            .border_color(gpui_kit::white())
            .shadow(vec![gpui_kit::BoxShadow {
                color: with_alpha(0x000000, 0.35),
                offset: point(px(0.), px(1.)),
                blur_radius: px(4.),
                spread_radius: px(0.),
                inset: false,
            }]);
        let mut hue = h_flex()
            .id("pop:color:hue")
            .relative()
            .h(px(HUE_TRACK_H))
            .w_full()
            .flex_shrink_0()
            .rounded(px(6.))
            .border_1()
            .border_color(p.card_border);
        let edge_radius = px(inner_border_radius(6.0, 1.0));
        for i in 0..8 {
            let h0 = i as f32 * 45.0;
            let h1 = (i + 1) as f32 * 45.0;
            let mut seg = div().flex_1().h_full().bg(linear_gradient(
                90.0,
                linear_color_stop(hsla(h0 / 360., 1., 0.5, 1.), 0.0),
                linear_color_stop(hsla(h1 / 360., 1., 0.5, 1.), 1.0),
            ));
            if i == 0 {
                seg = seg.rounded_l(edge_radius);
            }
            if i == 7 {
                seg = seg.rounded_r(edge_radius);
            }
            hue = hue.child(seg);
        }
        hue = hue
            .child(hue_thumb)
            .child(rect_probe_slot(
                self.navigation.filter_picker.hue_rect.clone(),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.filter_picker_begin_drag(FilterPickerDrag::Hue, ev.position, window, cx);
                }),
            );

        let input = self
            .navigation
            .filter_picker
            .hex_input
            .as_ref()
            .map(|(input, _)| input.clone());
        let input_row = if let Some(input) = input {
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .px(px(7.))
                .gap(px(6.))
                .rounded(px(7.))
                .bg(p.subtle)
                .items_center()
                .child(
                    div()
                        .w(px(13.))
                        .h(px(13.))
                        .flex_shrink_0()
                        .rounded(px(4.))
                        .bg(swatch)
                        .border_1()
                        .border_color(p.card_border),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(11.5))
                        .child(Input::new(&input).appearance(false)),
                )
        } else {
            h_flex()
                .flex_1()
                .h_full()
                .px(px(7.))
                .items_center()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(hex.clone())
        };

        v_flex()
            .mt(px(PICKER_TOP_GAP))
            .gap(px(PICKER_GAP))
            .flex_shrink_0()
            .child(sv_pad)
            .child(hue)
            .child(h_flex().h(px(HEX_ROW_H)).w_full().child(input_row))
    }

    // ---- 调色板交互 ----

    fn toggle_filter_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = !self.navigation.filter_picker.open;
        if open {
            if self.navigation.filter_picker.hsv.is_none() {
                let seed = self
                    .navigation
                    .filter_picker
                    .custom_hex
                    .clone()
                    .or_else(|| self.navigation.conds.colors.first().cloned());
                self.navigation.filter_picker.hsv = Some(
                    seed.as_deref()
                        .and_then(crate::color_space::hex_to_hsv)
                        .unwrap_or(Hsv::DEFAULT),
                );
            }
            self.ensure_filter_hex_input(window, cx);
            self.sync_filter_hex_input(window, cx);
        } else {
            self.navigation.filter_picker.drag = None;
        }
        self.navigation.filter_picker.open = open;
        cx.notify();
    }

    fn ensure_filter_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.filter_picker.hex_input.is_some() {
            return;
        }
        let hex = self.navigation.filter_picker.current_hex();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("#RRGGBB"));
        input.update(cx, |state, cx| state.set_value(hex, window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, window, cx| {
                if !matches!(ev, InputEvent::Change) || this.navigation.filter_picker.hex_syncing {
                    return;
                }
                let value = input.read(cx).value().to_string();
                let Some(hsv) = crate::color_space::hex_to_hsv(&value) else {
                    return;
                };
                let hex = crate::color_space::rgb_to_hex(crate::color_space::hsv_to_rgb(hsv));
                if !hex.eq_ignore_ascii_case(&this.navigation.filter_picker.current_hex()) {
                    this.navigation.filter_picker.hsv = Some(hsv);
                    this.apply_filter_custom_color(&hex, cx, true);
                    this.sync_filter_hex_input(window, cx);
                    cx.notify();
                }
            },
        );
        self.navigation.filter_picker.hex_input = Some((input, sub));
    }

    fn sync_filter_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self
            .navigation
            .filter_picker
            .hex_input
            .as_ref()
            .map(|(input, _)| input.clone())
        else {
            return;
        };
        let hex = self.navigation.filter_picker.current_hex();
        self.navigation.filter_picker.hex_syncing = true;
        input.update(cx, |state, cx| state.set_value(hex, window, cx));
        self.navigation.filter_picker.hex_syncing = false;
    }

    /// 把调色板当前色写入条件条：替换上一枚调色板自产色，保留其它已选预设。
    fn apply_filter_custom_color(&mut self, hex: &str, cx: &mut Context<Self>, force: bool) {
        let hex = hex.to_ascii_uppercase();
        let same_as_last = self
            .navigation
            .filter_picker
            .custom_hex
            .as_deref()
            .map(|old| old.eq_ignore_ascii_case(&hex))
            .unwrap_or(false);
        let already_selected = self
            .navigation
            .conds
            .colors
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&hex));
        // 拖拽时鼠标停住会连续收到同色事件：没有变化就不重复发查询。
        if !force && same_as_last && already_selected {
            return;
        }
        if let Some(old) = self.navigation.filter_picker.custom_hex.clone() {
            if !old.eq_ignore_ascii_case(&hex) {
                self.navigation
                    .conds
                    .colors
                    .retain(|c| !c.eq_ignore_ascii_case(&old));
            }
        }
        self.navigation.filter_picker.custom_hex = Some(hex.clone());
        if !self
            .navigation
            .conds
            .colors
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&hex))
        {
            self.navigation.conds.colors.push(hex);
        }
        let now = Instant::now();
        let due = self
            .navigation
            .filter_picker
            .last_query_at
            .map(|t| now.duration_since(t) >= Duration::from_millis(QUERY_THROTTLE_MS))
            .unwrap_or(true);
        if force || due {
            self.navigation.filter_picker.last_query_at = Some(now);
            self.request_query(true);
        }
        cx.notify();
    }

    /// 截图 / E2E：直接展开调色板（等价于点击彩虹小环）。
    #[cfg(feature = "devtools")]
    pub(crate) fn open_filter_picker_for_shot(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.navigation.filter_picker.open {
            self.toggle_filter_picker(window, cx);
        }
    }

    /// 截图 / E2E：把调色板设到指定色号并写入条件条（合法 HEX 才生效）。
    #[cfg(feature = "devtools")]
    pub(crate) fn set_filter_picker_hex_for_shot(
        &mut self,
        hex: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hsv) = crate::color_space::hex_to_hsv(hex) else {
            return;
        };
        self.navigation.filter_picker.hsv = Some(hsv);
        let hex = crate::color_space::rgb_to_hex(crate::color_space::hsv_to_rgb(hsv));
        self.apply_filter_custom_color(&hex, cx, true);
        self.sync_filter_hex_input(window, cx);
        cx.notify();
    }

    fn filter_picker_begin_drag(
        &mut self,
        kind: FilterPickerDrag,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.filter_picker.drag = Some(kind);
        self.filter_picker_update_at(kind, position, window, cx, true);
    }

    fn filter_picker_update_at(
        &mut self,
        kind: FilterPickerDrag,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
        force: bool,
    ) {
        let rect = match kind {
            FilterPickerDrag::Sv => self.navigation.filter_picker.sv_rect.get(),
            FilterPickerDrag::Hue => self.navigation.filter_picker.hue_rect.get(),
        };
        let Some([x, y, w, h]) = rect else {
            return;
        };
        let fx = ((position.x.as_f32() - x) / w.max(1.0)).clamp(0.0, 1.0);
        let fy = ((position.y.as_f32() - y) / h.max(1.0)).clamp(0.0, 1.0);
        let mut hsv = self.navigation.filter_picker.hsv();
        match kind {
            FilterPickerDrag::Sv => {
                hsv.s = fx;
                hsv.v = 1.0 - fy;
            }
            FilterPickerDrag::Hue => {
                hsv.h = (fx * 360.0).min(359.999);
            }
        }
        self.navigation.filter_picker.hsv = Some(hsv);
        let hex = crate::color_space::rgb_to_hex(crate::color_space::hsv_to_rgb(hsv));
        self.apply_filter_custom_color(&hex, cx, force);
        self.sync_filter_hex_input(window, cx);
    }

    pub(crate) fn filter_picker_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = self.navigation.filter_picker.drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.filter_picker_end_drag(window, cx);
            return;
        }
        self.filter_picker_update_at(kind, ev.position, window, cx, false);
    }

    pub(crate) fn filter_picker_end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.filter_picker.drag.take().is_none() {
            return;
        }
        self.navigation.filter_picker.last_query_at = Some(Instant::now());
        self.request_query(true);
        self.hist_push();
        self.sync_filter_hex_input(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::super::filter_popup::FILTER_PANEL_W;
    use super::*;

    #[::core::prelude::v1::test]
    fn picker_body_height_matches_the_compact_spec() {
        assert_eq!(RIBBON_H, 24.0);
        assert_eq!(SV_PAD_H, 96.0);
        assert_eq!(HUE_TRACK_H, 12.0);
        assert_eq!(HEX_ROW_H, 26.0);
        assert_eq!(PICKER_BODY_H, 154.0);
        assert_eq!(FILTER_PANEL_W, 268.0);
    }

    #[::core::prelude::v1::test]
    fn check_mark_contrast_flips_on_light_swatches() {
        // 白 / 黄底用深墨勾，蓝 / 黑底用白勾。
        assert_eq!(check_fg("#F5F5F5"), hsla(0., 0., 0.12, 1.));
        assert_eq!(check_fg("#E5B516"), hsla(0., 0., 0.12, 1.));
        assert_eq!(check_fg("#2563EB"), gpui_kit::white());
        assert_eq!(check_fg("#1C1C1E"), gpui_kit::white());
    }
}
