//! 三类网页剪藏模板（购物 / 选型 / 表格）的纯净阅读视图。
//!
//! 模板是 `Item.template` 的可选附加数据；普通文章仍走原 TextView 流程。
//! 这里只渲染结构化原页数据与本地模板图片，交互态（只看差异、仅看已选行、
//! 行勾选、折叠块、商品图切换）存在 `ClipReaderState::template_state`，切文章重置。

use std::path::PathBuf;

use fullfold_core::{ClipTemplate, MAX_TEMPLATE_IMAGES, ProductTemplate, TemplateField};

use crate::palette::{Palette, RADIUS_CARD, RADIUS_CONTROL, inner_border_radius};
use crate::reader_images::{ReaderImageResolver, ResolvedImage};

use super::*;

mod state;
mod tables;
pub(crate) use state::*;

#[derive(Clone, Copy)]
enum TemplateToggle {
    Conditions,
    Provenance,
    Context,
}

/// 模板内需要与正文一起走 reader_frames 预处理（动图首帧/超大图缩放/远程占位）的图片地址。
pub(crate) fn template_image_urls(template: Option<&ClipTemplate>) -> Vec<String> {
    let Some(ClipTemplate::Product(product)) = template else {
        return Vec::new();
    };
    product
        .images
        .iter()
        .take(MAX_TEMPLATE_IMAGES)
        .map(|image| image.url.trim().to_string())
        .filter(|url| !url.is_empty())
        .collect()
}

fn template_image_path(resolver: &ReaderImageResolver, url: &str) -> Option<PathBuf> {
    match resolver.resolve(url) {
        ResolvedImage::Local(path) => path.is_file().then_some(path),
        ResolvedImage::Raw(raw) if crate::reader_images::is_demo_asset_dest(&raw) => {
            Some(PathBuf::from(raw))
        }
        ResolvedImage::Raw(_) => None,
    }
}

fn missing_image_box(p: Palette, label: String) -> Div {
    v_flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .py(px(42.))
        .child(icon_el(IconName::ImageOff, 24., p.text_tertiary))
        .child(
            div()
                .text_size(px(12.))
                .text_color(p.text_tertiary)
                .child(label),
        )
}

use crate::ui::widgets::checkbox_visual;

fn toggle_pill_label(id: &'static str, label: String, checked: bool, p: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .gap(px(6.))
        .items_center()
        .px(px(8.))
        .py(px(5.))
        .rounded(px(RADIUS_CONTROL))
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover))
        .child(checkbox_visual(checked, &p))
        .child(
            div()
                .text_size(px(12.))
                .text_color(p.text_secondary)
                .child(label),
        )
}

fn disclosure_card(
    id: &'static str,
    label: String,
    open: bool,
    kind: TemplateToggle,
    paragraphs: Vec<String>,
    p: Palette,
    cx: &mut Context<AppView>,
) -> Div {
    let header = h_flex()
        .id(id)
        .w_full()
        .px(px(12.))
        .py(px(9.))
        .gap(px(6.))
        .items_center()
        .rounded(px(RADIUS_CARD))
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover))
        .child(icon_el(
            if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            },
            12.,
            p.text_tertiary,
        ))
        .child(
            div()
                .text_size(px(12.5))
                .text_color(p.text_secondary)
                .child(label),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if let Some(clip) = &mut this.clip_reader {
                let state = &mut clip.template_state;
                match kind {
                    TemplateToggle::Conditions => state.conditions_open = !state.conditions_open,
                    TemplateToggle::Provenance => state.provenance_open = !state.provenance_open,
                    TemplateToggle::Context => state.context_open = !state.context_open,
                }
            }
            cx.notify();
        }));
    let mut card = v_flex()
        .w_full()
        .rounded(px(RADIUS_CARD))
        .border_1()
        .border_color(p.divider)
        .bg(p.raised)
        .child(header);
    if open && !paragraphs.is_empty() {
        let mut body = v_flex()
            .w_full()
            .px(px(12.))
            .pt(px(8.))
            .pb(px(11.))
            .gap(px(6.))
            .border_t_1()
            .border_color(p.divider);
        for paragraph in paragraphs {
            body = body.child(
                div()
                    .w_full()
                    .text_size(px(12.5))
                    .line_height(relative(1.6))
                    .text_color(p.text_secondary)
                    .child(paragraph),
            );
        }
        card = card.child(body);
    }
    card
}

impl AppView {
    /// 在 `render_article_body` 抬头/提示条之后接管纯净阅读主体；快照切换仍走原路径。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_template_body(
        &mut self,
        item: &Item,
        template: &ClipTemplate,
        resolver: &ReaderImageResolver,
        pad_l: f32,
        pad_r: f32,
        font_size: f32,
        line_height: f32,
        head: Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let state = self
            .clip_reader
            .as_ref()
            .map(|clip| clip.template_state.clone())
            .unwrap_or_default();
        let mut content = v_flex().w_full().gap(px(14.)).pt(px(16.)).pb(px(30.));
        if let Some(source_line) = template_source_line(template)
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            content = content.child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child(source_line.to_string()),
            );
        }
        let body = match template {
            ClipTemplate::Product(product) => self.render_product_template(
                item,
                product,
                resolver,
                &state,
                p,
                font_size,
                line_height,
                cx,
            ),
            ClipTemplate::Selection(selection) => self.render_selection_template(
                item,
                selection,
                &state,
                p,
                font_size,
                line_height,
                cx,
            ),
            ClipTemplate::Table(table) => self.render_table_template(table, &state, p, cx),
        };
        content = content.child(body);
        div()
            .id("rp:template-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scrollbar()
            // 头部与正文共用同一滚动容器：标题、元信息与提示条随正文整体滚动。
            .child(
                div()
                    .w_full()
                    .pl(px(pad_l))
                    .pr(px(pad_r))
                    .child(head)
                    .child(content),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_product_template(
        &mut self,
        item: &Item,
        template: &ProductTemplate,
        resolver: &ReaderImageResolver,
        state: &TemplateViewState,
        p: Palette,
        font_size: f32,
        line_height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = v_flex().w_full().gap(px(14.));
        if let Some(subtitle) = template
            .subtitle
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            col = col.child(
                div()
                    .text_size(px((font_size - 0.5).clamp(13., 15.)))
                    .line_height(relative(line_height.max(1.4)))
                    .text_color(p.text_secondary)
                    .child(subtitle.to_string()),
            );
        }

        let shown_images: Vec<_> = template.images.iter().take(MAX_TEMPLATE_IMAGES).collect();
        if !shown_images.is_empty() {
            let index = state.image_index.min(shown_images.len() - 1);
            let active = shown_images[index];
            let mut card = div()
                .w_full()
                .min_h(px(240.))
                .rounded(px(RADIUS_CARD))
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center();
            card = card.child(match template_image_path(resolver, &active.url) {
                Some(_) => img(crate::reader_images::safe_static_source(
                    resolver,
                    &active.url,
                ))
                .max_w_full()
                .max_h(px(460.))
                .rounded(px(inner_border_radius(RADIUS_CARD, 1.0)))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
                None => missing_image_box(p, crate::i18n::t("图片未保存到本地").to_string())
                    .into_any_element(),
            });
            col = col.child(card);
            if shown_images.len() > 1 {
                let mut strip = h_flex().w_full().gap(px(8.)).flex_wrap();
                for (img_ix, image) in shown_images.iter().enumerate() {
                    let selected = img_ix == index;
                    let url = image.url.clone();
                    let mut thumb = div()
                        .id(format!("rp:tpl-thumb:{img_ix}"))
                        .w(px(58.))
                        .h(px(58.))
                        .rounded(px(RADIUS_CONTROL))
                        .border_1()
                        .border_color(if selected { p.accent } else { p.divider })
                        .bg(p.subtle)
                        .overflow_hidden()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center();
                    thumb = thumb.child(match template_image_path(resolver, &url) {
                        Some(_) => img(crate::reader_images::safe_static_source(resolver, &url))
                            .size_full()
                            .rounded(px(inner_border_radius(RADIUS_CONTROL, 1.0)))
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                        None => {
                            icon_el(IconName::ImageOff, 16., p.text_tertiary).into_any_element()
                        }
                    });
                    thumb = thumb.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(clip) = &mut this.clip_reader {
                            clip.template_state.image_index = img_ix;
                        }
                        cx.notify();
                    }));
                    strip = strip.child(thumb);
                }
                col = col.child(strip);
            }
        }

        if let Some(price) = template
            .price
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            col = col.child(
                h_flex()
                    .items_baseline()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(30.))
                            .font_weight(FontWeight::BOLD)
                            .line_height(relative(1.2))
                            .text_color(p.text)
                            .child(price.to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("剪藏时页面价").to_string()),
                    ),
            );
        } else {
            // 原页明确没有价格证据：保留模板但直接标明未提供，不推断、不借用其他商品价格。
            col = col.child(
                div()
                    .w_full()
                    .rounded(px(RADIUS_CARD))
                    .border_1()
                    .border_color(p.divider)
                    .bg(p.subtle)
                    .px(px(12.))
                    .py(px(10.))
                    .text_size(px(13.5))
                    .line_height(relative(1.45))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t("原页未提供价格").to_string()),
            );
        }

        let mut fields: Vec<&TemplateField> = Vec::new();
        for field in template
            .selected_variant
            .iter()
            .chain(template.attributes.iter())
        {
            if !field.label.trim().is_empty() || !field.value.trim().is_empty() {
                fields.push(field);
            }
        }
        if !fields.is_empty() {
            let mut card = v_flex()
                .w_full()
                .rounded(px(RADIUS_CARD))
                .border_1()
                .border_color(p.divider)
                .bg(p.raised)
                .p(px(12.))
                .gap(px(8.));
            for field in fields {
                card = card.child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(14.))
                        .child(
                            div()
                                .w(px(86.))
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .line_height(relative(1.45))
                                .text_color(p.text_tertiary)
                                .child(field.label.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px((font_size - 0.5).clamp(12.5, 14.)))
                                .line_height(relative(1.45))
                                .text_color(p.text)
                                .child(field.value.clone()),
                        ),
                );
            }
            col = col.child(card);
        }

        if !template.price_conditions.is_empty() {
            let paragraphs = into_paragraphs(&template.price_conditions);
            col = col.child(disclosure_card(
                "rp:tpl-conditions",
                crate::i18n::t("查看原页优惠和价格条件").to_string(),
                state.conditions_open,
                TemplateToggle::Conditions,
                paragraphs,
                p,
                cx,
            ));
        }
        let _ = item;
        col
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/reader_template_tests.rs"]
mod tests;
