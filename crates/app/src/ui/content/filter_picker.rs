//! 筛选浮层「主色」调色板本体：二维取色面、色相条、HEX 输入与拖拽交互。
//!
//! 色带（收起态）在 `filter_color.rs`；这里只负责展开后的取色与条件写入。

use super::filter_color::forget_custom_color_if_removed;
use super::*;
use crate::color_space::Hsv;
use crate::palette::{with_alpha, Palette, RADIUS_CONTROL};
use crate::state::nav_filter::FilterPickerDrag;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const SV_PAD_H: f32 = 96.0;
const HUE_TRACK_H: f32 = 12.0;
const PICKER_GAP: f32 = 7.0;
const PICKER_TOP_GAP: f32 = 6.0;
const HEX_ROW_H: f32 = 26.0;
pub(crate) const PICKER_BODY_H: f32 =
    PICKER_TOP_GAP + SV_PAD_H + PICKER_GAP + HUE_TRACK_H + PICKER_GAP + HEX_ROW_H;
const QUERY_THROTTLE_MS: u64 = 90;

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

/// 快捷色带预设色（大小写不敏感）。
fn is_quick_color(hex: &str) -> bool {
    POPUP_COLORS
        .iter()
        .any(|(value, _)| value.eq_ignore_ascii_case(hex))
}

/// 把调色板当前色写入条件：只替换上一枚自产色，用户点选的预设色不误删。
fn write_picker_color(custom_hex: &mut Option<String>, colors: &mut Vec<String>, hex: &str) {
    let hex = hex.to_ascii_uppercase();
    if let Some(old) = custom_hex.clone() {
        if !old.eq_ignore_ascii_case(&hex) && !is_quick_color(&old) {
            colors.retain(|color| !color.eq_ignore_ascii_case(&old));
        }
    }
    *custom_hex = Some(hex.clone());
    if !colors
        .iter()
        .any(|color| color.eq_ignore_ascii_case(&hex))
    {
        colors.push(hex);
    }
}

/// HEX 输入何时需要应用：与调色板期望色不同，或条件条已不含该色
/// （芯片条删除后重新输入同一色号必须能再次生效）。
fn hex_input_should_apply(value: &str, current_hex: &str, colors: &[String]) -> Option<Hsv> {
    let hsv = crate::color_space::hex_to_hsv(value)?;
    let hex = crate::color_space::rgb_to_hex(crate::color_space::hsv_to_rgb(hsv));
    let selected = colors
        .iter()
        .any(|color| color.eq_ignore_ascii_case(&hex));
    (!hex.eq_ignore_ascii_case(current_hex) || !selected).then_some(hsv)
}

/// 空值 / 非法色号（如 `#123`）失焦或回车时回滚到调色板当前色。
fn hex_input_needs_rollback(value: &str) -> bool {
    crate::color_space::hex_to_hsv(value).is_none()
}

impl AppView {
    pub(crate) fn render_color_picker(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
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
            .cursor_crosshair()
            // 纯色相底、白渐变、黑渐变三层严格重合在 border 内侧；
            // 外层不再铺满 border-box 的饱和色，避免四周露出 2px 亮色相框。
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(inner_radius)
                    .bg(hsla(hsv.h.rem_euclid(360.) / 360., 1., 0.5, 1.)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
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
                    .inset_0()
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

    /// 芯片条删除颜色后同步调色板记忆：删掉的是自产自定义色时一并清空。
    pub(crate) fn forget_filter_custom_color_if_removed(&mut self, hex: &str) {
        forget_custom_color_if_removed(
            &mut self.navigation.filter_picker,
            &self.navigation.conds.colors,
            hex,
        );
    }

    pub(crate) fn toggle_filter_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                match ev {
                    InputEvent::Focus => {
                        this.navigation.filter_picker.hex_focused = true;
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        this.navigation.filter_picker.hex_focused = false;
                        // 空值 / 半截色号（如 #123）失焦时回滚，绝不让输入框与调色板分裂。
                        let value = input.read(cx).value().to_string();
                        if hex_input_needs_rollback(&value) {
                            this.sync_filter_hex_input(window, cx);
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        // IME 组字候选确认的回车不得触发半截色号回滚。
                        if this.window_controls.ime_key_consumed.get() {
                            return;
                        }
                        let value = input.read(cx).value().to_string();
                        if hex_input_needs_rollback(&value) {
                            this.sync_filter_hex_input(window, cx);
                            cx.notify();
                        }
                    }
                    InputEvent::Change => {
                        if this.navigation.filter_picker.hex_syncing {
                            return;
                        }
                        let value = input.read(cx).value().to_string();
                        let current = this.navigation.filter_picker.current_hex();
                        let Some(hsv) = hex_input_should_apply(
                            &value,
                            &current,
                            &this.navigation.conds.colors,
                        ) else {
                            return;
                        };
                        this.navigation.filter_picker.hsv = Some(hsv);
                        let hex = crate::color_space::rgb_to_hex(
                            crate::color_space::hsv_to_rgb(hsv),
                        );
                        this.apply_filter_custom_color(&hex, cx, true);
                        this.hist_push();
                        this.sync_filter_hex_input(window, cx);
                        cx.notify();
                    }
                }
            },
        );
        self.navigation.filter_picker.hex_input = Some((input, sub));
    }

    pub(crate) fn sync_filter_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        // 只替换上一枚由调色板产出的自定义色；用户点选的预设色即使同值也绝不误删。
        write_picker_color(
            &mut self.navigation.filter_picker.custom_hex,
            &mut self.navigation.conds.colors,
            &hex,
        );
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

    /// 截图 / E2E：把键盘焦点给到 HEX 输入框（验证 Esc 关闭浮层）。
    #[cfg(feature = "devtools")]
    pub(crate) fn focus_filter_hex_for_shot(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((input, _)) = self.navigation.filter_picker.hex_input.as_ref() {
            let focus = input.read(cx).focus_handle(cx);
            // 实体刚创建时还没进入本帧元素树，等这一帧画完再聚焦。
            window.on_next_frame(move |window, cx| focus.focus(window, cx));
            cx.notify();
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
        let before = self.navigation.filter_picker.current_hex();
        self.navigation.filter_picker.hsv = Some(hsv);
        let hex = crate::color_space::rgb_to_hex(crate::color_space::hsv_to_rgb(hsv));
        let changed = !hex.eq_ignore_ascii_case(&before);
        let selected = self
            .navigation
            .conds
            .colors
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&hex));
        if changed || !selected {
            self.apply_filter_custom_color(&hex, cx, force);
        }
        // 只有色号真的变了才回写输入框，避免拖动时每帧打断输入/光标。
        if changed {
            self.sync_filter_hex_input(window, cx);
        }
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
    use crate::state::nav_filter::FilterPickerState;

    #[::core::prelude::v1::test]
    fn picker_body_height_matches_the_compact_spec() {
        assert_eq!(SV_PAD_H, 96.0);
        assert_eq!(HUE_TRACK_H, 12.0);
        assert_eq!(HEX_ROW_H, 26.0);
        assert_eq!(PICKER_BODY_H, 154.0);
        assert_eq!(FILTER_PANEL_W, 268.0);
    }

    #[::core::prelude::v1::test]
    fn picker_never_drops_user_clicked_preset_color() {
        let mut custom = Some("#2563EB".to_string());
        let mut colors = vec!["#2563EB".to_string()];
        write_picker_color(&mut custom, &mut colors, "#4A7C9B");
        assert!(colors.iter().any(|c| c == "#2563EB"), "预设色被误删");
        assert!(colors.iter().any(|c| c == "#4A7C9B"));
        assert_eq!(custom.as_deref(), Some("#4A7C9B"));
    }

    #[::core::prelude::v1::test]
    fn picker_replaces_previous_custom_color_only() {
        let mut custom = Some("#123456".to_string());
        let mut colors = vec!["#123456".to_string(), "#2563EB".to_string()];
        write_picker_color(&mut custom, &mut colors, "#ABCDEF");
        assert!(!colors.iter().any(|c| c.eq_ignore_ascii_case("#123456")));
        assert!(colors.iter().any(|c| c.eq_ignore_ascii_case("#ABCDEF")));
        assert!(colors.iter().any(|c| c.eq_ignore_ascii_case("#2563EB")));
    }

    #[::core::prelude::v1::test]
    fn hex_input_reactivates_same_color_after_chip_removed() {
        let current = "#4A7C9B";
        assert!(hex_input_should_apply(current, current, &[current.to_string()]).is_none());
        assert!(hex_input_should_apply("4a7c9b", current, &[]).is_some());
        assert!(hex_input_should_apply("#2563EB", current, &[]).is_some());
    }

    #[::core::prelude::v1::test]
    fn invalid_hex_requests_rollback() {
        assert!(hex_input_needs_rollback(""));
        assert!(hex_input_needs_rollback("#123"));
        assert!(hex_input_needs_rollback("#GGGGGG"));
        assert!(!hex_input_needs_rollback("#4A7C9B"));
        assert!(!hex_input_needs_rollback("4a7c9b"));
    }

    #[::core::prelude::v1::test]
    fn reset_clears_hsv_custom_and_drag_state() {
        let mut picker = FilterPickerState {
            open: true,
            hsv: Some(Hsv::DEFAULT),
            custom_hex: Some("#4A7C9B".to_string()),
            drag: Some(FilterPickerDrag::Sv),
            hex_focused: true,
            ..FilterPickerState::default()
        };
        picker.reset();
        assert!(!picker.open);
        assert_eq!(picker.hsv, None);
        assert_eq!(picker.custom_hex, None);
        assert_eq!(picker.drag, None);
        assert!(!picker.hex_focused);
    }
}
