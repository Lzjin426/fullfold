//! iCloud 照片底栏（只读标识 / 清除筛选 / 项数 / 缩放）与右侧年月导航轨。

use gpui_kit::component::h_flex;
use gpui_kit::component::slider::{Slider, SliderValue};

use super::apple_timeline::AppleTimelineLayout;
use super::*;
use crate::GRID_PAD_X;

const APPLE_FOOTER_H: f32 = 39.0;

impl AppView {
    pub(super) fn apple_header_height(&self) -> f32 {
        if self.collection.content_w < 760.0 {
            super::apple_header::APPLE_HEADER_NARROW_H
        } else {
            super::apple_header::APPLE_HEADER_H
        }
    }

    pub(super) fn render_apple_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let narrow = self.collection.content_w < 760.0;
        let total = if self.quiet.flat.is_empty() {
            0
        } else {
            self.quiet.apple.timeline.total_matching()
        };
        let mode = self.quiet.apple.date_mode;
        let show_zoom = matches!(mode, AppleDateMode::Day | AppleDateMode::Continuous);
        let filter_active = self.apple_header_any_filter();
        let clear_hover = self.hover_value("apple:footer:clear");
        let zoom_out_h = self.hover_value("apple:footer:zoom-out");
        let zoom_in_h = self.hover_value("apple:footer:zoom-in");
        let can_out = self.navigation.tile_scale > 145.0;
        let can_in = self.navigation.tile_scale < 355.0;

        // 缩放滑块与真实 tile_scale 同步（按钮/菜单/快捷键改动后下一帧对齐）。
        if show_zoom
            && let SliderValue::Single(v) = self.apple_zoom_slider.read(cx).value()
            && (v - self.navigation.tile_scale).abs() > 0.5
        {
            let cur = self.navigation.tile_scale;
            self.apple_zoom_slider
                .update(cx, |state, cx| state.set_value(cur, window, cx));
        }

        let mut left = h_flex().flex_shrink_0().items_center().gap(px(6.));
        left = left
            .child(icloud_icon(14., p.text_tertiary))
            .when(!narrow, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .whitespace_nowrap()
                        .child(crate::i18n::t("iCloud 照片 · 只读")),
                )
            });
        if filter_active {
            left = left.child(
                div()
                    .id("apple:footer:clear")
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(crate::palette::alpha_mul(p.hover, clear_hover))
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .cursor_pointer()
                    .hover(|d| d.text_color(p.text))
                    .child(crate::i18n::t("清除筛选"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("apple:footer:clear", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.clear_apple_date_range(Some(window), cx);
                        this.close_apple_menus();
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    })),
            );
        }

        let mut right = h_flex().flex_shrink_0().items_center().gap(px(6.));
        right = right.child(
            div()
                .text_size(px(11.5))
                .text_color(p.text_tertiary)
                .whitespace_nowrap()
                .child(crate::i18n::tf("{} 项", &[("0", total.to_string())])),
        );
        if show_zoom {
            let out_btn = div()
                .id("apple:footer:zoom-out")
                .w(px(24.))
                .h(px(24.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(crate::palette::alpha_mul(p.hover, zoom_out_h))
                .flex()
                .items_center()
                .justify_center()
                .when(can_out, |d| d.cursor_pointer())
                .opacity(if can_out { 1.0 } else { 0.35 })
                .child(icon_el(
                    IconName::Minus,
                    13.,
                    if can_out { p.text_secondary } else { p.text_tertiary },
                ))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("apple:footer:zoom-out", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if can_out {
                        this.adjust_tile_scale(-28.0);
                        if this.quiet_gallery_active() {
                            this.quiet.epoch += 1;
                        }
                        cx.notify();
                    }
                }));
            let in_btn = div()
                .id("apple:footer:zoom-in")
                .w(px(24.))
                .h(px(24.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(crate::palette::alpha_mul(p.hover, zoom_in_h))
                .flex()
                .items_center()
                .justify_center()
                .when(can_in, |d| d.cursor_pointer())
                .opacity(if can_in { 1.0 } else { 0.35 })
                .child(icon_el(
                    IconName::Plus,
                    13.,
                    if can_in { p.text_secondary } else { p.text_tertiary },
                ))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("apple:footer:zoom-in", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if can_in {
                        this.adjust_tile_scale(28.0);
                        if this.quiet_gallery_active() {
                            this.quiet.epoch += 1;
                        }
                        cx.notify();
                    }
                }));
            let slider = Slider::new(&self.apple_zoom_slider)
                .w(px(if narrow { 64. } else { 86. }))
                .h(px(20.))
                .bg(crate::palette::alpha_mul(p.text_secondary, 0.30))
                .text_color(p.text);
            right = right
                .child(out_btn)
                .child(div().flex_shrink_0().child(slider))
                .child(in_btn);
        }

        h_flex()
            .id("apple-footer")
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(APPLE_FOOTER_H))
            .px(px(GRID_PAD_X))
            .items_center()
            .justify_between()
            .bg(p.canvas)
            .border_t_1()
            .border_color(p.divider)
            .child(left)
            .child(right)
    }

    /// 右侧年月导航轨：仅按日 / 连续模式展示；点击跳到该月首卡，悬停显示年月标签。
    pub(super) fn render_apple_month_rail(
        &mut self,
        _layout: &AppleTimelineLayout,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mode = self.quiet.apple.date_mode;
        if !matches!(mode, AppleDateMode::Day | AppleDateMode::Continuous) {
            return div();
        }
        let months = self.quiet.apple.timeline.rail_months();
        if months.is_empty() {
            return div();
        }
        let active_ym = self.apple_header_anchor_ymd().map(|(y, m, _)| (y, m));
        let mut rail = v_flex()
            .absolute()
            .right(px(14.))
            .top(px(12.))
            .bottom(px(12.))
            .w(px(20.))
            .items_center()
            .justify_center()
            .gap(px(5.));
        for month in months.iter() {
            let y = month.year;
            let m = month.month;
            let first_flat = month.first_flat_ix;
            let key = format!("apple:rail:{y}-{m}");
            let hover = self.hover_value(&key);
            let active = active_ym == Some((y, m));
            let tick = div()
                .id(("apple:rail-tick", ((y as u32) << 8) | m))
                .relative()
                .w(px(18.))
                .h(px(12.))
                .flex()
                .items_center()
                .justify_end()
                .cursor_pointer()
                .occlude()
                .child(
                    div()
                        .w(px(if active { 12. } else { 7. }))
                        .h(px(if active { 3. } else { 2. }))
                        .rounded(px(2.))
                        .bg(if active {
                            p.text
                        } else {
                            crate::palette::alpha_mul(p.text_tertiary, 0.65 + hover * 0.35)
                        }),
                )
                .when(hover > 0.2 || active, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(20.))
                            .px(px(7.))
                            .h(px(20.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.divider)
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .text_size(px(11.))
                            .text_color(if active { p.text } else { p.text_secondary })
                            .child(format!("{y}年{m}月")),
                    )
                })
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    let next = if *h { Some((y, m)) } else { None };
                    if *h || this.quiet.apple.rail_hover_month == Some((y, m)) {
                        this.quiet.apple.rail_hover_month = next;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.apple_timeline_anchor_to(first_flat, 0.0);
                    cx.notify();
                }));
            rail = rail.child(tick);
        }
        rail
    }
}
