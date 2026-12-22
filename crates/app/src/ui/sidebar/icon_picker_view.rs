//! 图标浮层视图（从 `icon_picker.rs` 拆出，守住单文件体量红线）：
//! 顶部页签 + 恢复默认、双语搜索、色点、分组线性图标 / Emoji 网格与自定义输入。

use super::*;
use gpui_kit::component::input::{Enter, Escape, Input};

impl AppView {
    /// 渲染图标浮层：锚定所选文件夹/标签真实行框，窄屏内部滚动。
    pub(crate) fn render_icon_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (target, tab, search, custom, panel_focus, anim_value, tab_slide, ime_esc, ime_enter) = {
            let state = self.navigation.icon_picker.as_ref()?;
            let now = Instant::now();
            (
                state.target.clone(),
                state.tab,
                state.search.clone(),
                state.custom.clone(),
                state.panel_focus.clone(),
                state.anim.value(now).clamp(0.0, 1.0),
                state.tab_anim.value(now).clamp(0.0, 1.0),
                state.ime_esc_consumed.clone(),
                state.ime_enter_consumed.clone(),
            )
        };
        if !self.picker_target_exists(&target) {
            self.close_icon_picker(window, cx);
            return None;
        }
        let vw = self.viewport_w.max(1.0);
        let vh = self.viewport_h.max(1.0);
        let anchor_key = target.anchor_key();
        let Some(anchor) = self.navigation.tile_rects.get_visible(&anchor_key, vw, vh) else {
            self.close_icon_picker(window, cx);
            return None;
        };
        let p = self.palette;
        let (cur_icon, cur_color) = self.picker_target_style(&target);
        let query = search.read(cx).value().to_string();
        let width = picker_panel_width(vw);
        let est_h = estimate_panel_height(tab, &query, width);
        let placed = place_icon_picker(
            anchor,
            (width, est_h),
            crate::overlay_pos::Rect::new(0.0, 0.0, vw, vh),
        );
        let safe_h = (vh - 2.0 * crate::overlay_pos::SAFE_MARGIN).max(1.0);
        let cap_h = (safe_h - 2.0 * m::PAD).max(40.0);
        let content_w = (width - 2.0 * m::PAD).max(0.0);
        let tone = crate::palette::folder_tint(cur_color.as_deref(), &anchor_key);
        let is_folder_target = matches!(target, IconPickerTarget::Folder(_));
        let shift_y = -4.0 * (1.0 - anim_value);

        // —— 顶部：[ 图标 | Emoji ] 分段 + 右侧「恢复默认」——
        let seg_inactive = p.text_secondary;
        let seg_tab = |ix: usize, key: &'static str, label: &'static str, tab_kind: IconPickerTab| {
            let active = tab == tab_kind;
            div()
                .id(key)
                .relative()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::palette::concentric_radius(
                    crate::palette::RADIUS_TROUGH,
                    2.0 + metrics::SEG_TROUGH_BORDER,
                )))
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(seg_label_tint(p.text, seg_inactive, ix, tab_slide, 2))
                .when(ix == 0, |d| {
                    d.child(seg_slide_thumb(
                        &p,
                        tab_slide,
                        2,
                        2.0,
                        crate::palette::RADIUS_TROUGH,
                    ))
                })
                .child(crate::i18n::t(label))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.picker_set_tab(tab_kind, window, cx);
                }))
        };
        let seg = seg_trough_shell(&p)
            .w(px(142.))
            .h(px(26.))
            .flex_shrink_0()
            .child(seg_tab(0, "icon-picker:tab:line", "图标", IconPickerTab::Line))
            .child(seg_tab(1, "icon-picker:tab:emoji", "Emoji", IconPickerTab::Emoji));
        let reset_hover = self.hover_value("icon-picker:reset");
        let reset_btn = crate::ui::widgets::text_button(
            &p,
            "icon-picker:reset",
            crate::ui::widgets::TextButtonKind::Ghost,
            reset_hover,
        )
        .h(px(26.))
        .px(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::NORMAL)
        .child(crate::i18n::t("恢复默认"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("icon-picker:reset", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.picker_reset(window, cx);
        }));
        let top_row = h_flex()
            .w_full()
            .h(px(m::TOP_ROW_H))
            .items_center()
            .justify_between()
            .child(seg)
            .child(reset_btn);

        // —— 实时双语搜索 ——
        let search_focused = search.read(cx).focus_handle(cx).is_focused(window);
        let search_field = compact_field_shell(&p, search_focused)
            .w_full()
            .mt(px(m::SEARCH_MT))
            .child(icon_el(IconName::Search, 14., p.text_tertiary))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&search).appearance(false)),
            );

        // —— 线性图标页签：8 颗柔和语义色点 ——
        let mut body = v_flex().w_full().child(top_row).child(search_field);
        if !tab.is_emoji() {
            let active_dot = folder_color_index(cur_color.as_deref());
            let mut dots = h_flex()
                .w_full()
                .h(px(m::COLOR_ROW_H))
                .mt(px(m::COLOR_ROW_MT))
                .px(px(3.))
                .items_center()
                .justify_between()
                .flex_shrink_0();
            for (ix, hex) in crate::palette::FOLDER_COLORS.iter().enumerate() {
                let key = format!("icon-picker:dot:{ix}");
                let hover = self.hover_value(&key);
                let dot_tone = crate::palette::hex_to_hsla(&format!("#{hex:06X}"));
                dots = dots.child(
                    color_dot_shell(key, dot_tone, ix == active_dot, hover, &p)
                        .on_hover(cx.listener({
                            let key = format!("icon-picker:dot:{ix}");
                            move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.picker_pick_color(ix, window, cx);
                        })),
                );
            }
            body = body.child(dots);
        }

        // —— 图标 / Emoji 结果区 ——
        let groups = icon_catalog::grouped_entries(&query);
        let cols = icon_catalog::grid_columns(content_w).max(1);
        let cell_w = content_w / cols as f32;
        let mut results = v_flex().w_full();
        if groups.is_empty() {
            results = results.child(
                crate::ui::empty_state::empty_compact_hint(
                    if tab.is_emoji() {
                        crate::i18n::t("没有匹配的 Emoji").to_string()
                    } else {
                        crate::i18n::t("没有匹配的图标").to_string()
                    },
                    p.text_tertiary,
                )
                .w_full()
                .h(px(44.))
                .flex()
                .items_center()
                .justify_center(),
            );
        } else {
            for (group, entries) in groups {
                results = results.child(
                    div()
                        .mt(px(m::GROUP_TOP_GAP))
                        .mb(px(m::GROUP_BOTTOM_GAP))
                        .pl(px(5.))
                        .h(px(m::GROUP_LABEL_H))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t(group.label_key())),
                );
                let mut rows = v_flex().w_full().gap(px(m::PICK_ROW_GAP));
                for chunk in entries.chunks(cols) {
                    let mut row = h_flex().w_full().h(px(m::PICK_H)).items_center();
                    for entry in chunk {
                        let key = format!(
                            "icon-picker:pick:{}:{}",
                            if tab.is_emoji() { "e" } else { "l" },
                            entry.id
                        );
                        let hover = self.hover_value(&key);
                        let active = if tab.is_emoji() {
                            matches!(
                                cur_icon.as_ref(),
                                Some(spec)
                                    if spec.kind == IconKind::Emoji && spec.value == entry.emoji
                            )
                        } else {
                            match cur_icon.as_ref() {
                                Some(spec) if spec.kind == IconKind::Line => {
                                    spec.value.eq_ignore_ascii_case(entry.id)
                                }
                                Some(_) => false,
                                None => {
                                    is_folder_target
                                        && entry.id == fullfold_core::DEFAULT_FOLDER_LINE_ICON
                                }
                            }
                        };
                        let glyph: AnyElement = if tab.is_emoji() {
                            div()
                                .text_size(px(m::EMOJI_SIZE))
                                .line_height(relative(1.0))
                                .child(entry.emoji)
                                .into_any_element()
                        } else {
                            line_glyph(entry.id, m::ICON_SIZE, tone)
                        };
                        let key_hover = key.clone();
                        let icon_id = entry.id;
                        let emoji = entry.emoji;
                        let cell = tone_pick_shell(key, tone, active, hover, &p)
                            .child(glyph)
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key_hover, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if tab.is_emoji() {
                                    this.picker_pick_emoji(emoji, cx);
                                } else {
                                    this.picker_pick_line(icon_id, cx);
                                }
                            }));
                        row = row.child(
                            div()
                                .w(px(cell_w))
                                .h(px(m::PICK_H))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(cell),
                        );
                    }
                    rows = rows.child(row);
                }
                results = results.child(rows);
            }
        }
        body = body.child(results);

        // —— Emoji 页签：自定义输入（兼容组合 Emoji）——
        if tab.is_emoji() {
            let raw = custom.read(cx).value().to_string();
            let (valid, show_error) = custom_emoji_feedback(&raw);
            let custom_focused = custom.read(cx).focus_handle(cx).is_focused(window);
            let use_hover = self.hover_value("icon-picker:use");
            let use_btn = if valid.is_some() {
                crate::ui::widgets::text_button(
                    &p,
                    "icon-picker:use",
                    crate::ui::widgets::TextButtonKind::AccentSoft,
                    use_hover,
                )
                .h(px(26.))
                .px(px(8.))
                .text_size(px(12.))
                .font_weight(FontWeight::NORMAL)
                .child(crate::i18n::t("使用"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("icon-picker:use", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.picker_submit_custom(window, cx);
                }))
                .into_any_element()
            } else {
                crate::ui::widgets::text_button(
                    &p,
                    "icon-picker:use",
                    crate::ui::widgets::TextButtonKind::Ghost,
                    0.0,
                )
                .h(px(26.))
                .px(px(8.))
                .text_size(px(12.))
                .font_weight(FontWeight::NORMAL)
                .text_color(p.text_secondary)
                .opacity(0.55)
                .cursor(CursorStyle::Arrow)
                .child(crate::i18n::t("使用"))
                .into_any_element()
            };
            let custom_row = h_flex()
                .w_full()
                .mt(px(m::CUSTOM_TOP_GAP))
                .pt(px(m::CUSTOM_TOP_GAP))
                .border_t_1()
                .border_color(p.divider)
                .items_center()
                .gap(px(metrics::SPACE_8))
                .child(
                    compact_field_shell(&p, custom_focused)
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(&custom).appearance(false)),
                )
                .child(use_btn);
            let err_slot = div()
                .w_full()
                .h(px(m::CUSTOM_ERROR_H))
                .px(px(5.))
                .flex()
                .items_center()
                .text_size(px(11.))
                .text_color(p.danger)
                .child(if show_error {
                    crate::i18n::t("请输入单个有效的 Emoji")
                } else {
                    ""
                });
            body = body.child(custom_row).child(err_slot);
        }

        let scroll = v_flex()
            .id("icon-picker:scroll")
            .w_full()
            .max_h(px(cap_h))
            .overflow_y_scrollbar()
            .child(body);
        let panel = floating_panel_shell(&p)
            .id("icon-picker:panel")
            .w(px(width))
            .p(px(m::PAD))
            .track_focus(&panel_focus)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action::<Escape>({
                let search = search.clone();
                let custom = custom.clone();
                move |_, _, cx| {
                    if search.read(cx).is_composing() || custom.read(cx).is_composing() {
                        ime_esc.set(true);
                    }
                }
            })
            .capture_action::<Enter>(move |_, _, cx| {
                if search.read(cx).is_composing() || custom.read(cx).is_composing() {
                    ime_enter.set(true);
                }
            })
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                if !matches!(key, "escape" | "enter" | "return") {
                    return;
                }
                let is_escape = key == "escape";
                let (consumed, composing, custom_focused, emoji_tab) =
                    match this.navigation.icon_picker.as_ref() {
                        Some(state) => {
                            let consumed = if is_escape {
                                state.ime_esc_consumed.replace(false)
                            } else {
                                state.ime_enter_consumed.replace(false)
                            };
                            let composing = state.search.read(cx).is_composing()
                                || state.custom.read(cx).is_composing();
                            let custom_focused =
                                state.custom.read(cx).focus_handle(cx).is_focused(window);
                            (consumed, composing, custom_focused, state.tab.is_emoji())
                        }
                        None => return,
                    };
                // 组字态 Esc/Enter 先由输入法/InputState 消费；长按重复同样吞掉。
                if consumed || composing || ev.is_held {
                    cx.stop_propagation();
                    return;
                }
                if is_escape {
                    this.close_icon_picker(window, cx);
                    cx.stop_propagation();
                } else if emoji_tab && custom_focused {
                    this.picker_submit_custom(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(scroll);

        Some(
            crate::ui::shared::modal_shell::local_frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.close_icon_picker(window, cx);
                    }),
                )
                .child(
                    crate::ui::shared::modal_shell::anchored_top_left(placed.x, placed.y)
                        .mt(px(shift_y))
                        .opacity(anim_value)
                        .child(panel),
                ),
        )
    }
}
