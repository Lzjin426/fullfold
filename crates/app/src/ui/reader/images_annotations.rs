//! Reader pane image-clipping large preview (bounded animated playback + static fallback).

use super::*;

impl AppView {
    pub(super) fn render_clipped_image_body(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        // 动图原件请求后交有界播放器；静态图按文件头嗅探优先原件，真动图/Unknown 用首帧缩略图兜底。
        let original = self.original_for_preview(&item.id);
        let fallback = preferred_reader_image(
            original.clone(),
            self.thumb_for(&item.id, 1024),
            self.thumb_for(&item.id, 512),
        );
        let source = original.or_else(|| fallback.clone());
        let id = item.id.clone();
        let radius = crate::palette::RADIUS_CARD;
        let media: AnyElement = if let Some(animated) =
            crate::ui::animated_image::animated_or_none(
                window,
                cx,
                &format!("clipped:{}", item.id),
                source.clone(),
                fallback.clone(),
                ObjectFit::Contain,
                radius,
                false,
            ) {
            div().w_full().h(px(540.)).child(animated).into_any_element()
        } else {
            let safe = source
                .as_ref()
                .filter(|path| crate::animated_images::is_safe_static_original(path))
                .cloned()
                .or_else(|| {
                    fallback
                        .as_ref()
                        .filter(|path| crate::animated_images::is_safe_static_original(path))
                        .cloned()
                });
            match safe {
                Some(path) => crate::ui::widgets::asset_img(path)
                    .max_w_full()
                    .max_h(px(540.))
                    .rounded(px(radius))
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => img(crate::ui::animated_image::placeholder_image_source())
                    .max_w_full()
                    .max_h(px(540.))
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
            }
        };

        let source_url = item.source_url.clone();
        let open_source_url = item.open_source_url().map(str::to_string);
        let mut col = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .p(px(28.))
            .gap(px(14.))
            .items_center()
            .overflow_y_scrollbar();

        // 标题与来源
        let mut head = v_flex()
            .w_full()
            .max_w(px(780.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );
        if let Some(url) = source_url {
            let site = site_name(Some(&url)).unwrap_or_else(|| url.clone());
            head = head.child(
                h_flex()
                    .id("rp:img-origin")
                    .gap(px(5.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(p.accent)
                    .child(site)
                    .child(icon_el(IconName::ExternalLink, 11., p.accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let target = open_source_url.clone().unwrap_or_else(|| url.clone());
                        this.bg.send(Job::OpenUrl(target));
                        cx.notify();
                    })),
            );
        }
        col = col.child(head);

        // 图片本体（动态播放 / 静态首帧；点击或按空格进全屏缩放灯箱）
        let img_box = div()
            .id("rp:img-preview")
            .w_full()
            .max_w(px(780.))
            .min_h(px(240.))
            .max_h(px(560.))
            .rounded(px(radius))
            .bg(p.subtle)
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(ix) = this.collection.items.iter().position(|i| i.id == id) {
                    this.open_preview_with_window(ix, window, cx);
                    cx.notify();
                }
            }))
            .child(media);
        col = col.child(img_box);

        if !item.note.trim().is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(780.))
                    .p(px(12.))
                    .rounded(px(crate::palette::RADIUS_CARD))
                    .bg(p.subtle)
                    .text_size(px(13.))
                    .line_height(relative(1.6))
                    .text_color(p.text_secondary)
                    .child(item.note.clone()),
            );
        }

        col.into_any_element()
    }
}
