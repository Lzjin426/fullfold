//! 主图库顶栏筛选默认弹出的紧凑菜单（场景 12）。
//! 全部图片 / 横图 / 竖图、默认顺序 / 反向排列、清除筛选、8 色主色与「更多筛选」入口；
//! 高级入口复用既有完整筛选面板，两层共享 conds / sort。

use super::filter_popup::{sort_axis, sort_is_desc, sort_with, SortAxis};
use super::*;
use crate::palette::Palette;
use crate::ui::menu::{menu_item, MenuPanel};

/// 主稿 8 色主色点（顺序固定，`#74A75E` 按最新稿）。
pub(crate) const COMPACT_FILTER_TONES: [&str; 8] = [
    "#EFBD47",
    "#EE8555",
    "#D67793",
    "#9265CE",
    "#4D8DE5",
    "#3EB7AC",
    "#74A75E",
    "#858890",
];

/// 当前排序是否为主稿「默认顺序」：时间新→旧 / 标题 A→Z / 大小大→小。
pub(crate) fn sort_is_default_order(sort: Sort) -> bool {
    matches!(sort, Sort::AddedDesc | Sort::TitleAsc | Sort::SizeDesc)
}

pub(crate) fn sort_default_for_axis(sort: Sort) -> Sort {
    let axis = sort_axis(sort);
    sort_with(axis, axis != SortAxis::Title)
}

/// 主色点选与清除的纯语义：主色与横竖图共享同一「常规」维度，二者互斥。
/// 返回 `(后续方向, 后续颜色)`，空方向由调用方写回 `None`。
pub(crate) fn toggle_compact_tone(
    orientation: Option<crate::api::OrientationFilter>,
    colors: &[String],
    hex: &str,
) -> (Option<crate::api::OrientationFilter>, Vec<String>) {
    let selected = orientation.is_none()
        && colors.len() == 1
        && colors[0].eq_ignore_ascii_case(hex);
    if selected {
        (None, Vec::new())
    } else {
        let _ = orientation;
        (None, vec![hex.to_string()])
    }
}

impl AppView {
    fn compact_filter_row(
        &mut self,
        menu: &mut MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
        key: &'static str,
        icon: IconName,
        label: String,
        checked: bool,
        on_click: impl Fn(&mut AppView, &mut Window, &mut Context<AppView>) + 'static,
    ) {
        let hover = self.hover_value(key);
        let leading = if checked { IconName::Check } else { icon };
        let row = menu_item(key, leading, label, None, false, p, hover, cx)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                on_click(this, window, cx);
                cx.notify();
            }));
        menu.push(row, menu_metrics::ROW_H);
    }

    pub(crate) fn fill_compact_filter_popup(
        &mut self,
        menu: &mut MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
    ) {
        let orientation = self.navigation.conds.orientation;
        let colors = self.navigation.conds.colors.clone();
        let has_color = !colors.is_empty();
        let all_active = orientation.is_none() && !has_color;

        menu.block();
        self.compact_filter_row(
            menu,
            p,
            cx,
            "pop:filter:all",
            IconName::Images,
            crate::i18n::t("全部图片").to_string(),
            all_active,
            |this, _window, cx| {
                let changed = this.navigation.conds.orientation.is_some()
                    || !this.navigation.conds.colors.is_empty();
                this.navigation.conds.orientation = None;
                this.navigation.conds.colors.clear();
                if changed {
                    this.request_query(true);
                    this.hist_push();
                }
                cx.notify();
            },
        );
        for (key, value, label) in [
            (
                "pop:filter:landscape",
                crate::api::OrientationFilter::Landscape,
                crate::i18n::t("横图"),
            ),
            (
                "pop:filter:portrait",
                crate::api::OrientationFilter::Portrait,
                crate::i18n::t("竖图"),
            ),
        ] {
            let active = orientation == Some(value) && !has_color;
            self.compact_filter_row(
                menu,
                p,
                cx,
                key,
                IconName::Image,
                label.to_string(),
                active,
                move |this, _window, cx| {
                    let changed = this.navigation.conds.orientation != Some(value)
                        || !this.navigation.conds.colors.is_empty();
                    this.navigation.conds.orientation = Some(value);
                    this.navigation.conds.colors.clear();
                    if changed {
                        this.request_query(true);
                        this.hist_push();
                    }
                    cx.notify();
                },
            );
        }

        menu.block();
        let default_order = sort_is_default_order(self.navigation.sort);
        self.compact_filter_row(
            menu,
            p,
            cx,
            "pop:filter:order-default",
            IconName::ArrowUpDown,
            crate::i18n::t("默认顺序").to_string(),
            default_order,
            |this, _window, cx| {
                if !sort_is_default_order(this.navigation.sort) {
                    let next = sort_default_for_axis(this.navigation.sort);
                    this.apply_filter_sort(next, cx);
                }
            },
        );
        self.compact_filter_row(
            menu,
            p,
            cx,
            "pop:filter:order-reverse",
            IconName::ArrowUpDown,
            crate::i18n::t("反向排列").to_string(),
            !default_order,
            |this, _window, cx| {
                if sort_is_default_order(this.navigation.sort) {
                    let axis = sort_axis(this.navigation.sort);
                    let next = sort_with(axis, !sort_is_desc(this.navigation.sort));
                    this.apply_filter_sort(next, cx);
                }
            },
        );

        menu.block();
        self.compact_filter_row(
            menu,
            p,
            cx,
            "pop:filter:clear",
            IconName::RotateCcw,
            crate::i18n::t("清除筛选").to_string(),
            false,
            |this, window, cx| {
                this.navigation.conds.clear();
                this.navigation.filter_picker.reset();
                this.navigation.search_text.clear();
                this.navigation.search_debounce_at = None;
                let search = this.navigation.search.clone();
                search.update(cx, |state, cx| state.set_value("", window, cx));
                if this.navigation.sort != Sort::AddedDesc {
                    this.apply_filter_sort(Sort::AddedDesc, cx);
                } else {
                    this.request_query(true);
                    this.hist_push();
                }
            },
        );

        menu.block();
        let mut dots = h_flex()
            .w_full()
            .px(px(metrics::SPACE_4))
            .gap(px(6.))
            .items_center();
        for (ix, hex) in COMPACT_FILTER_TONES.iter().enumerate() {
            let key = format!("pop:filter:hue:{ix}");
            let hover = self.hover_value(&key);
            let active = orientation.is_none()
                && self.navigation.conds.colors.len() == 1
                && self
                    .navigation
                    .conds
                    .colors
                    .first()
                    .is_some_and(|c| c.eq_ignore_ascii_case(hex));
            let color = hex_to_hsla(hex);
            let hex_owned = hex.to_string();
            let key_hover = key.clone();
            dots = dots.child(
                div()
                    .id(key)
                    .w(px(22.))
                    .h(px(22.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(alpha_mul(p.hover, hover))
                    .focusable()
                    .tab_index(0)
                    .focus_visible(move |s| s.bg(alpha_mul(p.accent_soft, 0.9)))
                    .border_2()
                    .border_color(if active {
                        alpha_mul(color, 0.85)
                    } else {
                        crate::palette::transparent()
                    })
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .rounded_full()
                            .bg(color)
                            .border_1()
                            .border_color(alpha_mul(p.border, 0.4)),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key_hover, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let (next_orientation, next_colors) = toggle_compact_tone(
                            this.navigation.conds.orientation,
                            &this.navigation.conds.colors,
                            &hex_owned,
                        );
                        let changed = this.navigation.conds.orientation != next_orientation
                            || this.navigation.conds.colors != next_colors;
                        this.navigation.conds.orientation = next_orientation;
                        this.navigation.conds.colors = next_colors;
                        if changed {
                            this.request_query(true);
                            this.hist_push();
                        }
                        cx.notify();
                    })),
            );
        }
        let palette_block = v_flex()
            .w_full()
            .gap(px(2.))
            .child(
                div()
                    .px(px(8.))
                    .pt(px(2.))
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("主色")),
            )
            .child(dots);
        menu.push(palette_block, 50.0);

        menu.block();
        self.compact_filter_row(
            menu,
            p,
            cx,
            "pop:filter:more",
            IconName::SlidersHorizontal,
            crate::i18n::t("更多筛选").to_string(),
            false,
            |this, window, cx| {
                this.navigation.filter_picker.more_open = true;
                this.grid_focus.focus(window, cx);
                cx.notify();
            },
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_compact_filter_tests.rs"]
mod tests;
