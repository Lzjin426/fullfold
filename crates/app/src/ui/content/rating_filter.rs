//! 图库筛选浮层里的星级筛选：未评分 / 四星及以上 / 五星。

use super::filter_popup::{section_head, soft_chip, SEC_HEAD_TOTAL};
use super::*;
use crate::api::RatingFilter;
use crate::palette::Palette;

impl AppView {
    pub(super) fn push_rating_block(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        p: &Palette,
        cx: &mut Context<Self>,
    ) {
        if self.space != AppSpace::Gallery || self.quiet_gallery_active() {
            return;
        }
        menu.block();
        menu.push(section_head(crate::i18n::t("评分"), p), SEC_HEAD_TOTAL);
        let mut row = h_flex()
            .px(px(metrics::SPACE_4))
            .gap(px(metrics::SPACE_4))
            .flex_wrap()
            .flex_shrink_0();
        for (suffix, filter, label) in [
            ("four-plus", RatingFilter::AtLeast(4), crate::i18n::t("四星及以上")),
            ("five", RatingFilter::AtLeast(5), crate::i18n::t("五星")),
            ("unrated", RatingFilter::Unrated, crate::i18n::t("未评分")),
        ] {
            let key = format!("pop:rating:{suffix}");
            let selected = self.navigation.conds.rating == Some(filter);
            let hover = self.hover_value(&key);
            row = row.child(
                soft_chip(&key, label, selected, hover, p)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.navigation.conds.toggle_rating(filter);
                        this.request_query(true);
                        this.hist_push();
                        cx.notify();
                    })),
            );
        }
        menu.push(row, 24.0);
    }
}

/// 评分芯片文案（筛选条与入口共用）。
pub(crate) fn rating_filter_label(filter: RatingFilter) -> String {
    match filter {
        RatingFilter::Unrated => crate::i18n::t("未评分").to_string(),
        RatingFilter::AtLeast(4) => crate::i18n::t("四星及以上").to_string(),
        RatingFilter::AtLeast(5) => crate::i18n::t("五星").to_string(),
        RatingFilter::AtLeast(n) => crate::i18n::tf(
            "{n} 星及以上",
            &[("n", format!("{n}"))],
        ),
    }
}
