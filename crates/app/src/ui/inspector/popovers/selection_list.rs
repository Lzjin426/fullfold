//! 已选列表局部浮卡（场景 13 信息栏「查看已选」承接）。

use super::*;

impl AppView {
    pub(super) fn render_selection_list_card(
        &mut self,
        external: bool,
        w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let entries: Vec<(String, String, u64)> = if external {
            self.quiet
                .selection
                .iter()
                .filter_map(|key| {
                    let ix = self.quiet.index_by_key(key)?;
                    let img = self.quiet.flat.get(ix)?;
                    Some((key.clone(), img.name.clone(), img.size))
                })
                .collect()
        } else {
            self.collection
                .sel_items
                .iter()
                .map(|i| {
                    let label = if i.title.trim().is_empty() {
                        i.id.clone()
                    } else {
                        i.title.clone()
                    };
                    (i.id.clone(), label, i.bytes)
                })
                .collect()
        };
        let total = entries.len();
        let mut rows = v_flex().w_full().gap(px(2.));
        for (idx, (id, title, bytes)) in entries.into_iter().enumerate() {
            let key = format!("sellist:rm:{idx}");
            let h = self.hover_value(&key);
            let key_h = key.clone();
            rows = rows.child(
                h_flex()
                    .id(format!("sellist:row:{idx}"))
                    .h(px(30.))
                    .px(px(6.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(7.))
                    .bg(alpha_mul(p.hover, h * 0.6))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(fmt_size(bytes)),
                    )
                    .child(
                        div()
                            .id(key)
                            .flex_shrink_0()
                            .w(px(20.))
                            .h(px(20.))
                            .rounded_full()
                            .bg(alpha_mul(p.hover, h))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 11., p.text_secondary))
                            .on_hover(cx.listener(move |this, v: &bool, _, cx| {
                                this.set_hover_target(&key_h, if *v { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if external {
                                    this.quiet.selection.retain(|k| k != &id);
                                    if this.quiet.selection.len() <= 1 {
                                        this.close_inspector_popover(cx);
                                    }
                                } else {
                                    this.collection.selection.retain(|k| k != &id);
                                    this.load_selection();
                                    if this.collection.selection.len() <= 1 {
                                        this.close_inspector_popover(cx);
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            );
        }

        v_flex()
            .id("sellist:card")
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
                            .child(crate::i18n::tf("已选 {} 张", &[("0", total.to_string())])),
                    )
                    .child(
                        div()
                            .id("sellist:close")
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
                rows.max_h(px(220.))
                    .overflow_y_scrollbar()
                    .id("sellist:scroll"),
            )
    }
}
