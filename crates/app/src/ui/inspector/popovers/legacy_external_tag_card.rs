//! 外部只读仓库沿用基线标签浮卡样式与交互，不套用主图库改版。

use super::*;

impl AppView {
    pub(super) fn render_legacy_external_tag_popover_card(
        &mut self,
        batch: bool,
        external: bool,
        input: Entity<InputState>,
        w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let query = input.read(cx).value().to_string();
        let q_trim = query.trim().to_string();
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
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(6.))
                    .items_center()
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(p.accent, 0.10 + h * 0.10))
                    .cursor_pointer()
                    .child(icon_el(IconName::Plus, 13., p.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.accent)
                            .text_ellipsis()
                            .child(crate::i18n::tf(
                                "新建标签「{name}」",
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
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, h))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(if is_all || is_some { p.accent } else { p.border })
                            .bg(if is_all { p.accent } else { transparent() })
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(if is_all {
                                Some(icon_el(IconName::Check, 10., white()).into_any_element())
                            } else if is_some {
                                Some(div().w(px(6.)).h(px(2.)).rounded(px(1.)).bg(p.accent).into_any_element())
                            } else {
                                None
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(if is_all { p.text } else { p.text_secondary })
                            .text_ellipsis()
                            .child(format!("#{tag}")),
                    )
                    .on_hover(cx.listener(move |this, v: &bool, _, cx| {
                        this.set_hover_target(&key_h, if *v { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.stage_toggle_tag_in_popover(&tag_click, is_all, base_all, base_some, cx);
                    })),
            );
        }

        let in_esc = input.clone();
        let in_enter = input.clone();
        let ime_esc_consumed = match self.navigation.inspector_popover.as_ref() {
            Some(InspectorPopover::Tags {
                ime_esc_consumed, ..
            }) => ime_esc_consumed.clone(),
            _ => std::rc::Rc::new(std::cell::Cell::new(false)),
        };
        let done_h = self.hover_value("tagpop:done");
        let foot_label = if batch && !external {
            crate::i18n::t("保留各自的其他标签").to_string()
        } else {
            crate::i18n::tf("已选 {} 个", &[("0", selected_count.to_string())])
        };

        v_flex()
            .id("tagpop:card")
            .w(px(w))
            .p(px(10.))
            .gap(px(8.))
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
                let val = in_enter.read(cx).value().to_string();
                if !val.trim().is_empty() {
                    this.stage_create_tag_in_popover(val, cx);
                    in_enter.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                    cx.notify();
                }
            }))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(if batch && !external {
                                crate::i18n::tf("共同标签 · {} 张", &[("0", total_sel.to_string())])
                            } else {
                                crate::i18n::t("编辑标签").to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("tagpop:close")
                            .w(px(22.))
                            .h(px(22.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 13., p.text_tertiary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_inspector_popover(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w(px(0.)).child(Input::new(&input).appearance(false))),
            )
            .child(
                rows.max_h(px(160.))
                    .overflow_y_scrollbar()
                    .id("tagpop:scroll"),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(foot_label),
                    )
                    .child(
                        div()
                            .id("tagpop:done")
                            .h(px(26.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .bg(mix(p.subtle, p.hover, done_h))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(p.text)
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
