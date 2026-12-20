//! 右栏图库星级评分：仅单选/多选可见，点击同一星清除，混合值显示「评分不一」。

use super::*;

impl AppView {
    pub(crate) fn rating_stars(
        &self,
        value: u8,
        mixed: bool,
        on_rate: fn(&mut Self, u8, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let hovered: Option<u8> = (1..=5u8)
            .rev()
            .find(|star| self.hover_value(&format!("insp:rate:{star}")) > 0.5);
        let shown = hovered.unwrap_or(value);
        let gold = hex_to_hsla("#F5A623");
        let mut stars = h_flex().gap(px(2.)).items_center();
        for star in 1..=5u8 {
            let key = format!("insp:rate:{star}");
            let active = if hovered.is_some() {
                star <= shown
            } else {
                !mixed && star <= value
            };
            let color = if active { gold } else { p.text_tertiary };
            let hover_key = key.clone();
            let icon = if active {
                IconName::StarFill
            } else {
                IconName::Star
            };
            stars = stars.child(
                div()
                    .id(key)
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha_mul(p.hover, 0.7)))
                    .child(icon_el(icon, 18., color))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        on_rate(this, star, cx);
                    })),
            );
        }
        stars
    }

    pub(super) fn render_inspector_rating(&mut self, cx: &mut Context<Self>) -> Div {
        let Some((value, mixed)) = self.rating_selection() else {
            return div();
        };
        let p = self.palette;
        let stars = self.rating_stars(value, mixed, Self::rate_selection, cx);
        let label = if mixed {
            crate::i18n::t("评分不一")
        } else {
            crate::i18n::t("评分")
        };
        let uncertain = self.rating_uncertain();
        let refreshing = self.rating_refreshing();
        let status = if uncertain {
            crate::i18n::t("评分未确认").to_string()
        } else if mixed {
            String::new()
        } else if value > 0 {
            crate::i18n::tf("{value} 星", &[("value", format!("{value}"))])
        } else {
            crate::i18n::t("未评分").to_string()
        };
        let mut status_row = h_flex().gap(px(6.)).items_center().child(
            div()
                .text_size(px(metrics::TEXT_CAPTION))
                .text_color(if uncertain { p.danger } else { p.text_tertiary })
                .child(status),
        );
        if uncertain {
            let refresh_text = if refreshing {
                crate::i18n::t("正在刷新…").to_string()
            } else {
                crate::i18n::t("刷新").to_string()
            };
            let mut refresh = div()
                .id("insp:rate-refresh")
                .text_size(px(metrics::TEXT_CAPTION))
                .text_color(if refreshing {
                    p.text_tertiary
                } else {
                    p.accent
                })
                .child(refresh_text);
            if !refreshing {
                refresh = refresh
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.refresh_rating_selection(cx);
                    }));
            }
            status_row = status_row.child(refresh);
        }
        v_flex()
            .gap(px(metrics::SPACE_6))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(section_label(label, &p).when(mixed, |d| d.text_color(p.accent)))
                    .child(status_row),
            )
            .child(stars)
    }
}
