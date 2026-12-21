//! 顶栏活跃筛选药丸（场景 12：横竖图 + 颜色筛选，含一键 `×` 清除）。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::api::OrientationFilter;
use crate::palette::{alpha_mul, hex_to_hsla, Palette, RADIUS_PILL};
use crate::ui::widgets::icon_el;
use crate::{AppSpace, AppView, NavSel};

impl AppView {
    /// 渲染主图库顶栏标题右侧的活跃筛选药丸（横图/竖图 + 颜色）。
    pub(crate) fn render_toolbar_filter_chips(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        let is_quiet = matches!(self.navigation.nav, NavSel::QuietRepo(_));
        if is_quiet || self.space != AppSpace::Gallery {
            return out;
        }
        let total = self.navigation.conds.colors.len() + usize::from(self.navigation.conds.orientation.is_some());
        let compact = self.collection.content_w < 700.;
        if !compact && let Some(orient) = self.navigation.conds.orientation {
            let lbl = match orient {
                OrientationFilter::Landscape => crate::i18n::t("横图"),
                OrientationFilter::Portrait => crate::i18n::t("竖图"),
            };
            let ch = self.hover_value("tb:chip:orient");
            out.push(
                h_flex()
                    .id("tb:chip:orient")
                    .flex_shrink_0()
                    .h(px(22.))
                    .px(px(7.))
                    .gap(px(4.))
                    .items_center()
                    .rounded(px(RADIUS_PILL))
                    .bg(alpha_mul(p.accent, 0.12 + ch * 0.08))
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(p.accent)
                    .child(lbl)
                    .child(icon_el(IconName::X, 10., p.accent))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("tb:chip:orient", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.orientation = None;
                        this.request_query(true);
                        this.hist_push();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for hex in self.navigation.conds.colors.iter().take(usize::from(!compact && out.is_empty())) {
            let key = format!("tb:chip:color:{hex}");
            let key_h = key.clone();
            let hex_rm = hex.clone();
            let ch = self.hover_value(&key);
            let swatch = hex_to_hsla(hex);
            out.push(
                h_flex()
                    .id(key)
                    .flex_shrink_0()
                    .h(px(22.))
                    .pl(px(5.))
                    .pr(px(7.))
                    .gap(px(4.))
                    .items_center()
                    .rounded(px(RADIUS_PILL))
                    .bg(alpha_mul(p.hover, 0.55 + ch * 0.35))
                    .border_1()
                    .border_color(p.divider)
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(10.))
                            .h(px(10.))
                            .rounded_full()
                            .bg(swatch)
                            .border_1()
                            .border_color(p.border),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.text_secondary)
                            .child(hex.to_uppercase()),
                    )
                    .child(icon_el(IconName::X, 10., p.text_tertiary))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key_h, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.toggle_color(&hex_rm);
                        this.request_query(true);
                        this.hist_push();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let remaining = total.saturating_sub(out.len());
        if remaining > 0 {
            out.push(div().flex_shrink_0().text_color(p.text_secondary)
                .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                .child(if compact { remaining.to_string() } else { format!("+{remaining}") }).into_any_element());
        }
        out
    }
}
