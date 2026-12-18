//! 剪藏配图卡片：缩略图、序号、入库状态与「回到原文 / 在图库中查看」入口。

use super::*;
use crate::api::ClipImageEntry;
use crate::palette::Palette;
use crate::state::clip_images::ClipImageKey;

impl AppView {
    pub(super) fn render_clip_image_tile(
        &mut self,
        entry: &ClipImageEntry,
        tile_w: f32,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = ClipImageKey::of(entry);
        let selected = self.clip_images.is_selected(&key);
        let thumb = entry
            .file_path
            .as_deref()
            .and_then(|path| self.clip_thumb_for(path, 512));
        let thumb_failed = entry.file_path.as_deref().is_some_and(|path| {
            self.clip_images
                .thumb_failed
                .contains(&(path.to_path_buf(), 512))
        });
        let thumb_ready = thumb.is_some();
        let img_h = (tile_w * 0.70).round().clamp(96.0, 220.0);
        let mut meta_parts: Vec<String> = Vec::new();
        if let Some(author) = entry
            .author
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            meta_parts.push(author.to_string());
        }
        if let Some(site) = crate::state::clip_images::ClipImagesState::site_of(entry) {
            meta_parts.push(site);
        }
        if let Some(year) = crate::state::clip_images::ClipImagesState::year_of(entry) {
            meta_parts.push(format!("{year}"));
        }
        let meta = meta_parts.join(" · ");
        let in_gallery = entry.gallery_id.is_some() && !entry.gallery_trashed;
        let trashed = entry.gallery_id.is_some() && entry.gallery_trashed;
        let unconfirmed = entry.gallery_id.is_none() && entry.gallery_unconfirmed;

        let mut media = div()
            .id(format!("clip-img:media:{}:{}", entry.article_id, entry.dest))
            .relative()
            .w_full()
            .h(px(img_h))
            .bg(p.subtle)
            .overflow_hidden()
            .cursor_pointer();
        if let Some(path) = thumb {
            media = media.child(
                crate::ui::widgets::asset_img(path.as_path())
                    .size_full()
                    .rounded_t(px(crate::palette::inner_border_radius(
                        crate::palette::RADIUS_CARD,
                        1.0,
                    )))
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.library.image_cache),
            );
        }
        if !thumb_ready {
            let label = if entry.unavailable.is_some() {
                crate::i18n::t("图片不可用")
            } else if thumb_failed {
                crate::i18n::t("缩略图加载失败")
            } else {
                crate::i18n::t("缩略图加载中…")
            };
            media = media.child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .child(icon_el(IconName::Image, 22., p.text_tertiary))
                    .child(
                        div()
                            .px(px(8.))
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .text_align(TextAlign::Center)
                            .child(label),
                    ),
            );
        }
        media = media
            .child(
                div()
                    .absolute()
                    .left(px(6.))
                    .top(px(6.))
                    .w(px(18.))
                    .h(px(18.))
                    .rounded(px(9.))
                    .bg(if selected {
                        p.accent
                    } else {
                        alpha_mul(white(), 0.86)
                    })
                    .border_1()
                    .border_color(if selected { p.accent } else { p.card_border })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |d| d.child(icon_el(IconName::Check, 12., white()))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(6.))
                    .bottom(px(6.))
                    .px(px(5.))
                    .h(px(18.))
                    .rounded(px(5.))
                    .bg(alpha_mul(rgb(0x000000).into(), 0.55))
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .text_color(white())
                    .child(crate::i18n::tf(
                        "第 {index} / {total} 张",
                        &[
                            ("index", format!("{}", entry.index)),
                            ("total", format!("{}", entry.total)),
                        ],
                    )),
            );
        if in_gallery {
            media = media.child(
                div()
                    .absolute()
                    .right(px(6.))
                    .top(px(6.))
                    .px(px(6.))
                    .h(px(18.))
                    .rounded(px(5.))
                    .bg(alpha_mul(p.accent, 0.92))
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white())
                    .child(crate::i18n::t("已在图库")),
            );
        } else if trashed {
            media = media.child(
                div()
                    .absolute()
                    .right(px(6.))
                    .top(px(6.))
                    .px(px(6.))
                    .h(px(18.))
                    .rounded(px(5.))
                    .bg(alpha_mul(p.danger, 0.92))
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white())
                    .child(crate::i18n::t("已在回收站")),
            );
        } else if unconfirmed {
            media = media.child(
                div()
                    .absolute()
                    .right(px(6.))
                    .top(px(6.))
                    .px(px(6.))
                    .h(px(18.))
                    .rounded(px(5.))
                    .bg(alpha_mul(p.text_secondary, 0.88))
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white())
                    .child(crate::i18n::t("未确认")),
            );
        }

        let key_for_click = key.clone();
        let article_for_double = entry.article_id.clone();
        let dest_for_double = entry.dest.clone();
        media = media.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                if ev.click_count >= 2
                    && !ev.modifiers.control
                    && !ev.modifiers.platform
                    && !ev.modifiers.shift
                {
                    this.open_clip_image_at(
                        article_for_double.clone(),
                        dest_for_double.clone(),
                        window,
                        cx,
                    );
                    return;
                }
                this.handle_clip_tile_click(key_for_click.clone(), ev.modifiers, cx);
            }),
        );

        let mut actions = h_flex().w_full().gap(px(8.)).items_center().justify_between();
        if entry.unavailable.is_none() {
            let article_id = entry.article_id.clone();
            let dest = entry.dest.clone();
            actions = actions.child(
                div()
                    .id(format!("clip-img:origin:{}:{}", entry.article_id, entry.dest))
                    .text_size(px(11.))
                    .text_color(p.accent)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(crate::i18n::t("回到原文"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_clip_image_at(
                                article_id.clone(),
                                dest.clone(),
                                window,
                                cx,
                            );
                        }),
                    ),
            );
        } else {
            actions = actions.child(
                div()
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("图片不可用")),
            );
        }
        if let Some(gid) = entry.gallery_id.clone().filter(|_| !entry.gallery_trashed) {
            actions = actions.child(
                div()
                    .id(format!(
                        "clip-img:gallery:{}:{}",
                        entry.article_id, entry.dest
                    ))
                    .text_size(px(11.))
                    .text_color(p.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.accent).underline())
                    .child(crate::i18n::t("在图库中查看"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.leave_clip_images_view();
                            this.request_locate_gallery_item(gid.clone(), cx);
                        }),
                    ),
            );
        }

        let border = if selected { p.accent } else { p.card_border };
        v_flex()
            .relative()
            .w(px(tile_w))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(media)
            .child(
                v_flex()
                    .w_full()
                    .px(px(9.))
                    .py(px(7.))
                    .gap(px(3.))
                    .child(
                        div()
                            .w_full()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(entry.article_title.clone()),
                    )
                    .when(!meta.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .text_ellipsis()
                                .child(meta),
                        )
                    })
                    .child(actions),
            )
    }
}
