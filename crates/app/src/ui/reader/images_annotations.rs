//! Reader pane images annotations.

use super::*;

impl AppView {
    pub(super) fn render_clipped_image_body(&mut self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        // 动图（GIF/WebP/APNG/AVIF）大图页只用静态 1024 首帧缩略图，避免 GPUI 全帧解码。
        let original = if crate::is_animated_ext(&item.ext) {
            None
        } else {
            self.original_for_preview(&item.id)
        };
        let orig = preferred_reader_image(
            &item.ext,
            original,
            self.thumb_for(&item.id, 1024),
            self.thumb_for(&item.id, 512),
        );
        let source_url = item.source_url.clone();
        let id = item.id.clone();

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
                        this.bg.send(Job::OpenUrl(url.clone()));
                        cx.notify();
                    })),
            );
        }
        col = col.child(head);

        // 图片本体（点击或按空格进全屏缩放灯箱）
        let img_box = div()
            .id("rp:img-preview")
            .w_full()
            .max_w(px(780.))
            .min_h(px(240.))
            .max_h(px(560.))
            .rounded(px(12.))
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
                    this.open_preview_with_window(ix, window);
                    cx.notify();
                }
            }))
            .children(orig.map(|path| {
                crate::ui::widgets::asset_img(path)
                    .max_w_full()
                    .max_h(px(540.))
                    .rounded(px(12.))
                    .object_fit(ObjectFit::Contain)
            }));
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
