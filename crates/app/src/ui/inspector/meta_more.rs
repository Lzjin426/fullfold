//! 主图库单图信息栏「更多」折叠（评分 / 出处 / EXIF 默认收起）。
//! 复用既有只读控件与数据，不改外部只读信息栏。

use super::*;
use crate::api::Item;

impl AppView {
    pub(super) fn render_inspector_meta_more(
        &mut self,
        item: &Item,
        exif: &Exif,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let has_meta = self.rating_selection().is_some() || !item.sources.is_empty();
        let has_exif = exif_has_any(exif);
        if !has_meta && !has_exif {
            return None;
        }
        let key = "insp:more-info";
        let hover = self.hover_value(key);
        let open = self.interaction.meta_more_open;
        let mut more = v_flex()
            .pt(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .gap(px(metrics::SPACE_8))
            .child(
                h_flex()
                    .id(key)
                    .h(px(28.))
                    .px(px(4.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, hover))
                    .gap(px(6.))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .child(section_label(crate::i18n::t("更多"), &p))
                    .child(icon_el(
                        if open { IconName::ChevronDown } else { IconName::ChevronRight },
                        metrics::ICON_ROW,
                        mix(p.text_tertiary, p.text_secondary, hover),
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("insp:more-info", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.interaction.meta_more_open = !this.interaction.meta_more_open;
                        cx.notify();
                    })),
            );
        if open {
            if has_meta {
                more = more.child(self.render_inspector_meta_extras(item, cx));
            }
            if let Some(exif_sec) = self.render_exif_section(exif, cx) {
                more = more.child(exif_sec);
            }
        }
        Some(more)
    }
}
