//! 主图库标签编辑器浮卡（V9 场景 20）。

use super::*;

impl AppView {
    pub(super) fn render_local_tag_popover_card(
        &mut self,
        batch: bool,
        external: bool,
        input: Entity<InputState>,
        w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let query = input.read(cx).value().to_string();
        let q_trim = query.trim().trim_start_matches('#').trim().to_string();
        let q_low = q_trim.to_lowercase();

        let (staged_add, staged_remove, staged_create) = match self.navigation.inspector_popover.as_ref() {
            Some(InspectorPopover::Tags {
                staged_add,
                staged_remove,
                staged_create,
                ..
            }) => (staged_add.clone(), staged_remove.clone(), staged_create.clone()),
            _ => (HashSet::new(), HashSet::new(), Vec::new()),
        };
        let (mut all_tags, sel_items_tags): (Vec<String>, Vec<Vec<String>>) = if external {
            let cur = self.quiet.external_tags.view.visible_tags().to_vec();
            let mut all: Vec<String> =
                self.collection.tags.iter().map(|t| t.name.clone()).collect();
            for t in &cur {
                if !all.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                    all.push(t.clone());
                }
            }
            (all, vec![cur])
        } else if batch {
            (
                self.collection.tags.iter().map(|t| t.name.clone()).collect(),
                self.collection
                    .sel_items
                    .iter()
                    .map(|i| i.tags.clone())
                    .collect(),
            )
        } else {
            let cur = self
                .collection
                .sel_item
                .as_ref()
                .map(|(_, i, _)| i.tags.clone())
                .unwrap_or_default();
            (
                self.collection.tags.iter().map(|t| t.name.clone()).collect(),
                vec![cur],
            )
        };
        for created in &staged_create {
            if !all_tags.iter().any(|t| t.eq_ignore_ascii_case(created)) {
                all_tags.push(created.clone());
            }
        }
        let total_sel = sel_items_tags.len().max(1);
        let exact_exists = !q_trim.is_empty()
            && all_tags.iter().any(|t| t.eq_ignore_ascii_case(&q_trim));

        let mut rows = v_flex().w_full().gap(px(2.));
        if !external && !q_trim.is_empty() && !exact_exists {
            let create_name = q_trim.clone();
            let in_clear = input.clone();
            let h = self.hover_value("tagpop:create");
            rows = rows.child(
                h_flex()
                    .id("tagpop:create")
                    .h(px(29.))
                    .px(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, h))
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .focus_visible(move |st| st.bg(alpha_mul(p.accent_soft, 0.9)))
                    .child(icon_el(IconName::Plus, 13., p.text_tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(crate::i18n::tf(
                                "添加「{name}」",
                                &[("name", q_trim.clone())],
                            )),
                    )
                    .on_hover(cx.listener(|this, v: &bool, _, cx| {
                        this.set_hover_target("tagpop:create", if *v { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.stage_create_tag_in_popover(create_name.clone(), cx);
                        in_clear.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                        cx.notify();
                    })),
            );
        }

        let mut selected_count = 0usize;
        for tag in &all_tags {
            let hit_count = sel_items_tags.iter().filter(|ts| ts.contains(tag)).count();
            let base_all = hit_count == total_sel && total_sel > 0;
            let base_some = hit_count > 0 && !base_all;
            let is_all = if staged_add.contains(tag) {
                true
            } else if staged_remove.contains(tag) {
                false
            } else {
                base_all
            };
            let is_some = !staged_add.contains(tag) && !staged_remove.contains(tag) && base_some;
            if is_all {
                selected_count += 1;
            }
            if !q_low.is_empty() && !tag.to_lowercase().contains(&q_low) {
                continue;
            }
            let key = format!("tagpop:row:{tag}");
            let h = self.hover_value(&key);
            let tag_click = tag.clone();
            let key_h = key.clone();
            rows = rows.child(
                h_flex()
                    .id(key)
                    .h(px(29.))
                    .px(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, h))
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .focus_visible(move |st| st.bg(alpha_mul(p.accent_soft, 0.9)))
                    .child(icon_el(IconName::Tag, 13., p.text_tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(tag.clone()),
                    )
                    .when(is_all, |row| row.child(icon_el(IconName::Check, 13., p.accent)))
                    .when(!is_all && is_some, |row| {
                        row.child(icon_el(IconName::Minus, 12., p.accent))
                    })
                    .on_hover(cx.listener(move |this, v: &bool, _, cx| {
                        this.set_hover_target(&key_h, if *v { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.stage_toggle_tag_in_popover(&tag_click, is_all, base_all, base_some, cx);
                    })),
            );
        }

        let done_h = self.hover_value("tagpop:done");
        let close_h = self.hover_value("tagpop:close");
        let foot_label = if batch && !external {
            crate::i18n::t("保留各自的其他标签").to_string()
        } else {
            crate::i18n::tf("已选 {} 个", &[("0", selected_count.to_string())])
        };
        let header_label = if batch && !external {
            crate::i18n::tf("共同标签 · {} 张", &[("0", total_sel.to_string())])
        } else {
            crate::i18n::t("编辑标签").to_string()
        };
        let in_nav = input.clone();
        let in_esc = input.clone();
        let in_enter = input.clone();
        let ime_esc_consumed = match self.navigation.inspector_popover.as_ref() {
            Some(InspectorPopover::Tags {
                ime_esc_consumed, ..
            }) => ime_esc_consumed.clone(),
            _ => std::rc::Rc::new(std::cell::Cell::new(false)),
        };

        v_flex()
            .id("tagpop:card")
            .w(px(w))
            .p(px(10.))
            .gap(px(6.))
            .rounded(px(14.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action::<Escape>(move |_, _, cx| {
                if in_esc.read(cx).is_composing() {
                    ime_esc_consumed.set(true);
                }
            })
            .capture_action::<Enter>(cx.listener(move |this, _, window, cx| {
                if in_enter.read(cx).is_composing() {
                    return;
                }
                let val = in_enter
                    .read(cx)
                    .value()
                    .trim()
                    .trim_start_matches('#')
                    .trim()
                    .to_string();
                if !val.is_empty() {
                    this.stage_create_tag_in_popover(val, cx);
                    in_enter.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                if !matches!(key, "up" | "down") {
                    return;
                }
                if in_nav.read(cx).focus_handle(cx).is_focused(window) {
                    return;
                }
                if key == "down" {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
                cx.stop_propagation();
                let _ = this;
                cx.notify();
            }))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .min_h(px(26.))
                    .pl(px(5.))
                    .pb(px(1.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(header_label),
                    )
                    .child(
                        div()
                            .id("tagpop:close")
                            .focusable()
                            .tab_index(0)
                            .focus_visible(move |st| st.bg(alpha_mul(p.accent_soft, 0.9)))
                            .w(px(22.))
                            .h(px(22.))
                            .rounded(px(11.))
                            .bg(alpha_mul(p.hover, close_h))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 14., p.text_secondary))
                            .on_hover(cx.listener(|this, v: &bool, _, cx| {
                                this.set_hover_target("tagpop:close", if *v { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_inspector_popover(cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded(px(7.))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.border)
                    .items_center()
                    .child(icon_el(IconName::Search, 13., p.text_tertiary))
                    .child(div().flex_1().min_w(px(0.)).child(Input::new(&input).appearance(false))),
            )
            .child(
                rows.h(px(155.))
                    .overflow_y_scrollbar()
                    .id("tagpop:scroll"),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .min_h(px(26.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .pl(px(5.))
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(foot_label),
                    )
                    .child(
                        crate::ui::widgets::text_button(
                            &p,
                            "tagpop:done",
                            crate::ui::widgets::TextButtonKind::Primary,
                            done_h,
                        )
                        .h(px(25.))
                        .px(px(11.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .focusable()
                        .tab_index(0)
                        .child(crate::i18n::t("完成"))
                        .on_hover(cx.listener(|this, v: &bool, _, cx| {
                            this.set_hover_target("tagpop:done", if *v { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.commit_tag_popover(cx);
                        })),
                    ),
            )
    }
}
