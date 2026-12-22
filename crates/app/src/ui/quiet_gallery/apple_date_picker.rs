//! iCloud 照片日期选择弹层（方案 A：4×3 月份网格 + 折叠自定义范围）。
//!
//! 顶部年份步进与「全部日期」复位；中部按真实 UTC 年月聚合区分有素材/选中/无素材月份；
//! 底部默认收起为单行入口，展开后双列等宽起止输入、快捷预设与整齐操作行。
//! 弹层锚定真实触发按钮（见 `apple_header_controls.rs`），点外或 Esc 收起并还焦。

use super::super::apple_header_controls::{MenuGrid, MenuKeys};
use super::{format_ymd, parse_ymd};
use super::*;
use crate::palette::{Palette, alpha_mul, mix};
use crate::ui::menu::{popover_field_shell, popover_focus_outline, popover_panel};
use gpui_kit::component::input::Input;

const PICKER_W: f32 = 336.;
const PICKER_PAD: f32 = 12.;
const PICKER_CELL_H: f32 = 33.;
const PICKER_GRID_GAP: f32 = 5.;

fn keyed_focus(window: &mut Window, cx: &mut Context<AppView>, key: String) -> FocusHandle {
    window
        .use_keyed_state(key, cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
}

fn picker_button(
    key: String,
    bg: Hsla,
    fg: Hsla,
    height: f32,
    pad_x: f32,
) -> Stateful<Div> {
    h_flex()
        .id(key)
        .h(px(height))
        .px(px(pad_x))
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .bg(bg)
        .text_color(fg)
        .items_center()
        .justify_center()
        .gap(px(metrics::SPACE_6))
        .text_size(px(metrics::CONTROL_FONT))
        .whitespace_nowrap()
        .flex_shrink_0()
        .cursor_pointer()
}

fn picker_focus(element: Stateful<Div>, handle: &FocusHandle, p: &Palette) -> Stateful<Div> {
    popover_focus_outline(
        element.track_focus(handle).focusable().tab_index(0),
        p,
    )
}

fn picker_hover(element: Stateful<Div>, key: String, cx: &mut Context<AppView>) -> Stateful<Div> {
    element.on_hover(cx.listener(move |this, h: &bool, _, cx| {
        this.set_hover_target(&key, if *h { 1. } else { 0. });
        cx.notify();
    }))
}

impl AppView {
    /// 打开日期选择器时重置浏览视图：定位到当前筛选/锚点年份，年份网格与范围折叠都收起。
    pub(crate) fn reset_apple_date_picker_view(&mut self) {
        let today_year = local_today_ymd().0;
        let year = picker_initial_year(
            self.quiet.apple.scope_month,
            self.quiet.apple.scope_year,
            self.apple_header_anchor_ymd().map(|d| d.0),
            self.quiet.apple.timeline.latest_year(),
            today_year,
        );
        self.quiet.apple.date_picker_year = Some(year);
        self.quiet.apple.date_picker_year_grid = false;
        self.quiet.apple.date_picker_expanded = false;
        self.quiet.apple.date_range_error = None;
    }

    /// 点击月份：切到按日视图、限定到该年月并滚动定位到首项（沿用既有语义）。
    pub(crate) fn select_apple_date_month(
        &mut self,
        year: i32,
        month: u32,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_apple_menus();
        trigger.focus(window, cx);
        self.clear_apple_date_scope(Some(window), cx);
        self.quiet.apple.date_mode = AppleDateMode::Day;
        self.quiet.apple.scope_year = Some(year);
        self.quiet.apple.scope_month = Some((year, month));
        self.quiet.apple.date_picker_year = Some(year);
        self.quiet.apple.date_picker_year_grid = false;
        self.quiet.pending_scroll_y = Some(0.);
        cx.notify();
    }

    /// 快捷预设只填值不提交，等待用户点「应用」。
    fn fill_apple_date_draft(
        &mut self,
        from: Ymd,
        to: Ymd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ent) = self.quiet.apple.date_from_input.clone() {
            ent.update(cx, |st, cx| st.set_value(format_ymd(from), window, cx));
        }
        if let Some(ent) = self.quiet.apple.date_to_input.clone() {
            ent.update(cx, |st, cx| st.set_value(format_ymd(to), window, cx));
        }
        self.quiet.apple.date_range_error = None;
        cx.notify();
    }

    pub(crate) fn build_apple_date_picker(
        &mut self,
        trigger: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, MenuKeys) {
        let p = self.palette;
        let id = "apple:date-menu";
        let scroll = window
            .use_keyed_state(format!("{id}:scroll"), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let mut keys = MenuKeys {
            rows: Vec::new(),
            scroll,
            grid: None,
        };

        let viewport = window.viewport_size();
        let avail_w = (viewport.width.as_f32() - 2. * crate::overlay_pos::SAFE_MARGIN).max(0.);
        let width = PICKER_W.min(avail_w);
        let max_h = (viewport.height.as_f32()
            - self.apple_header_height()
            - crate::overlay_pos::SAFE_MARGIN
            - crate::overlay_pos::TRIGGER_GAP)
            .max(140.);
        let body_max_h = (max_h - PICKER_PAD * 2.).max(0.);

        let today = local_today_ymd();
        let draft_from = self
            .quiet
            .apple
            .date_from_input
            .as_ref()
            .and_then(|e| parse_ymd(&e.read(cx).value()).ok().flatten());
        let draft_to = self
            .quiet
            .apple
            .date_to_input
            .as_ref()
            .and_then(|e| parse_ymd(&e.read(cx).value()).ok().flatten());
        let active_preset = active_preset(draft_from, draft_to, today);

        let year_months = self.quiet.apple.timeline.year_months();
        let years = available_years(year_months.as_slice());
        let anchor_year = self.apple_header_anchor_ymd().map(|d| d.0);
        let (current_year, year_grid, expanded, selected_month, all_dates) = {
            let a = &self.quiet.apple;
            let year = a.date_picker_year.unwrap_or_else(|| {
                picker_initial_year(
                    a.scope_month,
                    a.scope_year,
                    anchor_year,
                    a.timeline.latest_year(),
                    today.0,
                )
            });
            (
                year,
                a.date_picker_year_grid,
                a.date_picker_expanded,
                a.scope_month,
                all_dates_selected(a.date_from, a.date_to, a.scope_year, a.scope_month),
            )
        };

        // ---------- 顶部导航条 ----------
        let prev_key = "apple:date:prev".to_string();
        let prev_hover = self.hover_value(&prev_key);
        let prev_handle = keyed_focus(window, cx, prev_key.clone());
        let year_key = "apple:date:year".to_string();
        let year_hover = self.hover_value(&year_key);
        let year_handle = keyed_focus(window, cx, year_key.clone());
        let next_key = "apple:date:next".to_string();
        let next_hover = self.hover_value(&next_key);
        let next_handle = keyed_focus(window, cx, next_key.clone());
        let all_key = "apple:date:all".to_string();
        let all_hover = self.hover_value(&all_key);
        let all_handle = keyed_focus(window, cx, all_key.clone());

        let prev_target = step_picker_year(&years, current_year, true);
        let next_target = step_picker_year(&years, current_year, false);

        let mut build_step = |key: &str,
                          hover_key: String,
                          hover: f32,
                          handle: FocusHandle,
                          target: Option<i32>,
                          older: bool|
         -> Stateful<Div> {
            let fg = if target.is_some() {
                p.text_secondary
            } else {
                p.text_tertiary
            };
            let bg = if target.is_some() {
                alpha_mul(p.hover, hover)
            } else {
                alpha_mul(p.hover, 0.)
            };
            let icon = if older {
                IconName::ChevronLeft
            } else {
                IconName::ChevronRight
            };
            let mut btn = picker_button(key.to_string(), bg, fg, 30., 6.)
                .child(icon_el(icon, metrics::ICON_ROW, fg));
            if let Some(target) = target {
                keys.rows.push((handle.clone(), 0));
                let years_c = years.clone();
                let same_focus = handle.clone();
                let year_focus = year_handle.clone();
                btn = picker_hover(picker_focus(btn, &handle, &p), hover_key, cx).on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.quiet.apple.date_picker_year = Some(target);
                        let keep = step_picker_year(&years_c, target, older).is_some();
                        if keep {
                            same_focus.focus(window, cx);
                        } else {
                            year_focus.focus(window, cx);
                        }
                        cx.notify();
                    }),
                );
            } else {
                btn = btn.opacity(0.35);
            }
            btn
        };
        let prev_btn = build_step("apple:date:prev", prev_key, prev_hover, prev_handle, prev_target, true);
        let next_btn = build_step("apple:date:next", next_key, next_hover, next_handle, next_target, false);

        let year_label = if year_grid {
            crate::i18n::t("选择年份").to_string()
        } else {
            crate::i18n::tf("{year}年", &[("year", current_year.to_string())])
        };
        let year_bg = alpha_mul(p.hover, year_hover);
        let year_btn = picker_button(year_key.clone(), year_bg, p.text, 30., 6.)
            .flex_shrink(1.)
            .min_w(px(0.))
            .text_size(px(metrics::TEXT_BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(year_label),
            )
            .child(icon_el(IconName::ChevronDown, metrics::ICON_ROW, p.text_secondary));
        keys.rows.push((year_handle.clone(), 0));
        let year_focus = year_handle.clone();
        let year_btn = picker_hover(picker_focus(year_btn, &year_handle, &p), year_key, cx)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.quiet.apple.date_picker_year_grid =
                    !this.quiet.apple.date_picker_year_grid;
                year_focus.focus(window, cx);
                cx.notify();
            }));

        let (all_bg, all_fg) = if all_dates {
            (
                mix(p.accent_soft, alpha_mul(p.accent, 0.20), all_hover * 0.5),
                p.accent,
            )
        } else {
            (
                mix(p.subtle, p.hover, all_hover),
                mix(p.text_secondary, p.text, all_hover),
            )
        };
        let all_btn = picker_button(all_key.clone(), all_bg, all_fg, 26., 10.)
            .rounded(px(crate::palette::RADIUS_PILL))
            .text_size(px(metrics::TEXT_CAPTION))
            .child(crate::i18n::t("全部日期"));
        keys.rows.push((all_handle.clone(), 0));
        let trigger_c = trigger.clone();
        let all_btn = picker_hover(picker_focus(all_btn, &all_handle, &p), all_key, cx)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.close_apple_menus();
                this.clear_apple_date_scope(Some(window), cx);
                trigger_c.focus(window, cx);
                cx.notify();
            }));

        let year_group = h_flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .gap(px(2.))
            .child(prev_btn)
            .child(year_btn)
            .child(next_btn);
        let top_row = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(year_group)
            .child(all_btn);

        // ---------- 4×3 月份网格 / 年份视图 ----------
        let mut nav_cells: Vec<(FocusHandle, usize)> = Vec::new();
        let grid_section: AnyElement = if year_grid {
            if years.is_empty() {
                div()
                    .w_full()
                    .mt(px(10.))
                    .py(px(18.))
                    .flex()
                    .justify_center()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("暂无可跳转的年份"))
                    .into_any_element()
            } else {
                let mut grid = div()
                    .w_full()
                    .grid()
                    .grid_cols(GRID_COLS as u16)
                    .gap(px(PICKER_GRID_GAP))
                    .mt(px(10.));
                for (pos, &y) in years.iter().enumerate() {
                    let key = format!("apple:date:year:{y}");
                    let hover = self.hover_value(&key);
                    let handle = keyed_focus(window, cx, key.clone());
                    keys.rows.push((handle.clone(), 1));
                    nav_cells.push((handle.clone(), pos));
                    let selected = y == current_year;
                    let bg = if selected {
                        mix(p.accent_soft, alpha_mul(p.accent, 0.20), hover * 0.5)
                    } else {
                        alpha_mul(p.hover, hover)
                    };
                    let fg = if selected {
                        p.accent
                    } else {
                        mix(p.text, p.accent, hover)
                    };
                    let label = crate::i18n::tf("{year}年", &[("year", y.to_string())]);
                    let year_focus = year_handle.clone();
                    let btn = picker_button(key.clone(), bg, fg, PICKER_CELL_H, 6.)
                        .w_full()
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(label);
                    let btn = picker_hover(picker_focus(btn, &handle, &p), key, cx).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.quiet.apple.date_picker_year = Some(y);
                            this.quiet.apple.date_picker_year_grid = false;
                            year_focus.focus(window, cx);
                            cx.notify();
                        }),
                    );
                    grid = grid.child(btn);
                }
                grid.into_any_element()
            }
        } else {
            let cells = month_grid(current_year, year_months.as_slice(), selected_month);
            let mut grid = div()
                .w_full()
                .grid()
                .grid_cols(GRID_COLS as u16)
                .gap(px(PICKER_GRID_GAP))
                .mt(px(10.));
            for cell in cells {
                let label = picker_month_label(cell.month);
                if cell.has_assets {
                    let key = format!("apple:date:month:{}", cell.month);
                    let hover = self.hover_value(&key);
                    let handle = keyed_focus(window, cx, key.clone());
                    keys.rows.push((handle.clone(), 1));
                    nav_cells.push((handle.clone(), (cell.month - 1) as usize));
                    let bg = if cell.selected {
                        mix(p.accent_soft, alpha_mul(p.accent, 0.20), hover * 0.5)
                    } else {
                        alpha_mul(p.hover, hover)
                    };
                    let fg = if cell.selected {
                        p.accent
                    } else {
                        mix(p.text, p.accent, hover)
                    };
                    let trigger_c = trigger.clone();
                    let btn = picker_button(key.clone(), bg, fg, PICKER_CELL_H, 4.)
                        .w_full()
                        .font_weight(if cell.selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(label);
                    let btn = picker_hover(picker_focus(btn, &handle, &p), key, cx).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.select_apple_date_month(
                                current_year,
                                cell.month,
                                &trigger_c,
                                window,
                                cx,
                            );
                        }),
                    );
                    grid = grid.child(btn);
                } else {
                    // 无素材月份始终弱化不可点；若当前筛选仍停在该月则保留浅高亮。
                    let (bg, fg, opacity) = if cell.selected {
                        (p.accent_soft, p.accent, 0.72)
                    } else {
                        (crate::palette::transparent(), p.text_tertiary, 0.4)
                    };
                    grid = grid.child(
                        div()
                            .w_full()
                            .h(px(PICKER_CELL_H))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(crate::palette::RADIUS_CONTROL))
                            .bg(bg)
                            .text_size(px(metrics::CONTROL_FONT))
                            .text_color(fg)
                            .opacity(opacity)
                            .cursor_default()
                            .child(label),
                    );
                }
            }
            grid.into_any_element()
        };
        if !nav_cells.is_empty() {
            keys.grid = Some(MenuGrid {
                cells: nav_cells,
                len: if year_grid { years.len() } else { MONTHS as usize },
                cols: GRID_COLS,
            });
        }

        // ---------- 底部折叠范围入口 ----------
        let fold_key = "apple:date:fold".to_string();
        let fold_hover = self.hover_value(&fold_key);
        let fold_handle = keyed_focus(window, cx, fold_key.clone());
        let fold_fg = mix(p.text_secondary, p.text, fold_hover);
        let fold_chevron = if expanded {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        };
        let fold_btn = h_flex()
            .id(fold_key.clone())
            .w_full()
            .h(px(30.))
            .px(px(5.))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(alpha_mul(p.hover, fold_hover))
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(icon_el(IconName::Calendar, metrics::ICON_ROW, p.text_secondary))
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(fold_fg)
                    .child(crate::i18n::t("自定义日期范围")),
            )
            .child(
                div()
                    .ml_auto()
                    .flex_shrink_0()
                    .child(icon_el(fold_chevron, metrics::ICON_ROW, p.text_secondary)),
            );
        keys.rows.push((fold_handle.clone(), 2));
        let fold_focus = fold_handle.clone();
        let fold_btn = picker_focus(picker_hover(fold_btn, fold_key, cx), &fold_handle, &p)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.quiet.apple.date_picker_expanded =
                    !this.quiet.apple.date_picker_expanded;
                fold_focus.focus(window, cx);
                cx.notify();
            }));
        let fold_section = v_flex()
            .w_full()
            .mt(px(11.))
            .child(sep(&p))
            .child(fold_btn.mt(px(7.)));

        // ---------- 折叠抽屉：快捷预设 / 双列日期输入 / 校验 / 清除应用 ----------
        let drawer = if expanded {
            let mut drawer = v_flex().w_full();

            let mut quick = h_flex().w_full().gap(px(6.)).mt(px(12.)).px(px(3.));
            for preset in DatePreset::ALL {
                let key = format!("apple:date:preset:{}", preset.key());
                let hover = self.hover_value(&key);
                let handle = keyed_focus(window, cx, key.clone());
                keys.rows.push((handle.clone(), 3));
                let picked = active_preset == Some(preset);
                let (bg, fg) = if picked {
                    (
                        mix(p.accent_soft, alpha_mul(p.accent, 0.20), hover * 0.5),
                        p.accent,
                    )
                } else {
                    (
                        mix(p.subtle, p.hover, hover),
                        mix(p.text_secondary, p.text, hover),
                    )
                };
                let btn = picker_button(key.clone(), bg, fg, 26., 4.)
                    .flex_1()
                    .flex_shrink(1.)
                    .min_w(px(0.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .text_size(px(metrics::TEXT_CAPTION))
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(preset.label()),
                    );
                let focus_c = handle.clone();
                let btn = picker_hover(picker_focus(btn, &handle, &p), key, cx).on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let (from, to) = preset_range(preset, today);
                        this.fill_apple_date_draft(from, to, window, cx);
                        focus_c.focus(window, cx);
                        cx.notify();
                    }),
                );
                quick = quick.child(btn);
            }
            drawer = drawer.child(quick);

            let from_ent = self.quiet.apple.date_from_input.clone();
            let to_ent = self.quiet.apple.date_to_input.clone();
            let mut start_shell = popover_field_shell(&p);
            if let Some(ent) = &from_ent {
                start_shell = start_shell.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(ent).appearance(false)),
                );
            }
            let mut end_shell = popover_field_shell(&p);
            if let Some(ent) = &to_ent {
                end_shell = end_shell.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(ent).appearance(false)),
                );
            }
            let field_label = |text: &'static str| {
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_secondary)
                    .whitespace_nowrap()
                    .child(text)
            };
            let fields = h_flex()
                .w_full()
                .items_end()
                .gap(px(6.))
                .pt(px(6.))
                .px(px(3.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(5.))
                        .child(field_label(crate::i18n::t("开始日期")))
                        .child(start_shell),
                )
                .child(
                    div()
                        .w(px(14.))
                        .h(px(32.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child("—"),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(5.))
                        .child(field_label(crate::i18n::t("结束日期")))
                        .child(end_shell),
                );
            drawer = drawer.child(fields);
            for ent in [&from_ent, &to_ent].into_iter().flatten() {
                keys.rows.push((ent.read(cx).focus_handle(cx), 3));
            }
            if let Some(err) = self.quiet.apple.date_range_error.clone() {
                drawer = drawer.child(
                    div()
                        .w_full()
                        .px(px(3.))
                        .pt(px(6.))
                        .child(inline_status(&p, p.danger, err)),
                );
            }

            let clear_key = "apple:date:clear".to_string();
            let clear_hover = self.hover_value(&clear_key);
            let clear_handle = keyed_focus(window, cx, clear_key.clone());
            keys.rows.push((clear_handle.clone(), 3));
            let clear = popover_focus_outline(
                text_button(&p, &clear_key, TextButtonKind::Ghost, clear_hover)
                    .whitespace_nowrap()
                    .child(crate::i18n::t("清除筛选"))
                    .track_focus(&clear_handle)
                    .focusable()
                    .tab_index(0),
                &p,
            )
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&clear_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_apple_menus();
                this.clear_apple_date_range(Some(window), cx);
                cx.notify();
            }));

            let apply_key = "apple:date:apply".to_string();
            let apply_hover = self.hover_value(&apply_key);
            let apply_handle = keyed_focus(window, cx, apply_key.clone());
            keys.rows.push((apply_handle.clone(), 3));
            let apply = popover_focus_outline(
                text_button(&p, &apply_key, TextButtonKind::Primary, apply_hover)
                    .whitespace_nowrap()
                    .child(crate::i18n::t("应用"))
                    .track_focus(&apply_handle)
                    .focusable()
                    .tab_index(0),
                &p,
            )
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&apply_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.apply_apple_date_range(window, cx);
            }));
            drawer = drawer.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .pt(px(12.))
                    .px(px(3.))
                    .child(clear)
                    .child(apply),
            );
            drawer.into_any_element()
        } else {
            div().into_any_element()
        };

        let mut body = v_flex()
            .id(format!("{id}:body"))
            .w_full()
            .max_h(px(body_max_h))
            .overflow_y_scroll()
            .track_scroll(&keys.scroll)
            .child(top_row)
            .child(grid_section)
            .child(fold_section);
        if expanded {
            body = body.child(drawer);
        }
        let panel = popover_panel(&p, id, width, PICKER_PAD, max_h, body);
        (panel, keys)
    }
}
