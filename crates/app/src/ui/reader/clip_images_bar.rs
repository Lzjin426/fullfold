//! 阅读器底部的正文配图入库状态条：只展示入库状态。

use super::*;
use crate::api::ArticleImageState;

impl AppView {
    pub(super) fn render_reader_image_adopt_bar(&mut self, _cx: &mut Context<Self>) -> Div {
        let Some(clip) = self.clip_reader.as_ref() else {
            return div();
        };
        let total = clip.image_adopt.dests.len();
        if total == 0 {
            return div();
        }
        let mut in_gallery = 0usize;
        let mut unlinked = 0usize;
        let mut trashed = 0usize;
        let mut unusable = 0usize;
        for dest in &clip.image_adopt.dests {
            match clip.image_adopt.status_for(dest) {
                Some(ArticleImageState::InGallery { .. }) => in_gallery += 1,
                Some(ArticleImageState::InGalleryUnlinked { .. }) => unlinked += 1,
                Some(ArticleImageState::InTrash { .. }) => trashed += 1,
                Some(ArticleImageState::Unusable { .. }) => unusable += 1,
                _ => {}
            }
        }
        let p = self.palette;
        let mut summary = crate::i18n::tf(
            "正文配图：已入库 {in_gallery} / {total} 张",
            &[
                ("in_gallery", format!("{in_gallery}")),
                ("total", format!("{total}")),
            ],
        );
        if unlinked > 0 {
            summary.push_str(&crate::i18n::tf(
                " · {unlinked} 张待补出处",
                &[("unlinked", format!("{unlinked}"))],
            ));
        }
        if trashed > 0 {
            summary.push_str(&crate::i18n::tf(
                " · {trashed} 张在回收站",
                &[("trashed", format!("{trashed}"))],
            ));
        }
        if unusable > 0 {
            summary.push_str(&crate::i18n::tf(
                " · {unusable} 张不可用",
                &[("unusable", format!("{unusable}"))],
            ));
        }
        h_flex()
            .w_full()
            .mt(px(crate::ui::metrics::SPACE_16))
            .px(px(10.))
            .h(px(32.))
            .gap(px(8.))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(p.subtle)
            .items_center()
            .justify_start()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(IconName::Image, 13., p.text_secondary))
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .text_ellipsis()
                            .child(summary),
                    ),
            )
    }
}
