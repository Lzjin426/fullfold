//! 阅读器抬头下方的正文配图入库状态条：展示已入库 X / Y 张并打开「挑选配图」。

use super::*;
use crate::api::ArticleImageState;

impl AppView {
    pub(super) fn render_reader_image_adopt_bar(&mut self, cx: &mut Context<Self>) -> Div {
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
        let pending = !clip.image_adopt.pending.is_empty();
        let sheet_open = self.clip_images.pick.is_some();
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
        let key = "rp:pick-images";
        let hover = self.hover_value(key);
        let label = if pending {
            crate::i18n::t("正在查询…")
        } else if sheet_open {
            crate::i18n::t("收起挑选")
        } else {
            crate::i18n::t("挑选配图")
        };
        let btn = text_button(&p, key, TextButtonKind::Secondary, hover)
            .h(px(24.))
            .px(px(8.))
            .text_size(px(11.5))
            .cursor_pointer()
            .child(label)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:pick-images", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.clip_images.pick.is_some() {
                    this.close_image_pick_sheet(cx);
                } else {
                    this.open_image_pick_sheet(cx);
                }
            }));
        h_flex()
            .w_full()
            .mt(px(6.))
            .px(px(10.))
            .h(px(32.))
            .gap(px(8.))
            .rounded(px(8.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .items_center()
            .justify_between()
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
            .child(btn)
    }
}
