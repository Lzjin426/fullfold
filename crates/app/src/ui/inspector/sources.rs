//! 图库图片出处：右栏展示「出现于 N 篇剪藏」，点击可回到原文对应配图。

use std::path::PathBuf;

use super::*;
use crate::api::{Item, ResolvedItemSource};
use crate::palette::inner_border_radius;

impl AppView {
    /// 单选图片的右栏扩展区：评分 + 出处（非图片或无出处时不占位）。
    pub(super) fn render_inspector_meta_extras(
        &mut self,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_rating = self.rating_selection().is_some();
        let sources = self.render_inspector_sources(item, cx);
        if !has_rating && sources.is_none() {
            return div().into_any_element();
        }
        let mut wrap = v_flex().gap(px(14.));
        if has_rating {
            wrap = wrap.child(self.render_inspector_rating(cx));
        }
        if let Some(sources) = sources {
            wrap = wrap.child(sources);
        }
        wrap.into_any_element()
    }

    fn render_inspector_sources(
        &mut self,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if item.kind != ItemKind::Image || item.sources.is_empty() {
            return None;
        }
        let p = self.palette;
        let cached = self.clip_images.sources.get(&item.id).cloned();
        let mut section = v_flex().gap(px(metrics::SPACE_6));
        match cached {
            None => {
                // 首次进入尚未触发请求：下一帧消费前不占位，仅主动补发一次。
                self.request_item_sources(&item.id, cx);
                return None;
            }
            Some(entry) => match entry.result {
                None => {
                    section = section.child(section_label(crate::i18n::t("出处"), &p)).child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("正在读取出处…")),
                    );
                }
                Some(Err(error)) => {
                    section = section.child(section_label(crate::i18n::t("出处"), &p)).child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.danger)
                            .child(crate::error_copy::humanize(&error)),
                    );
                }
                Some(Ok(list)) if list.is_empty() => {
                    section = section.child(section_label(crate::i18n::t("出处"), &p)).child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("原剪藏已删除，或出处不属于当前资料库")),
                    );
                }
                Some(Ok(list)) => {
                    let count = list.len();
                    let mut items: Vec<(ResolvedItemSource, Option<PathBuf>)> = list
                        .into_iter()
                        .map(|source| {
                            let thumb = source
                                .file_path
                                .as_deref()
                                .and_then(|path| self.clip_thumb_for(path, 256));
                            (source, thumb)
                        })
                        .collect();
                    section = section.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(section_label(
                                crate::i18n::tf(
                                    "出现于 {count} 篇剪藏",
                                    &[("count", format!("{count}"))],
                                )
                                .as_str(),
                                &p,
                            ))
                            .child(
                                div()
                                    .text_size(px(metrics::TEXT_CAPTION))
                                    .text_color(p.text_tertiary)
                                    .child(crate::i18n::t("点击回到原文配图")),
                            ),
                    );
                    let mut cards = v_flex().gap(px(metrics::SPACE_6));
                    for (source, thumb) in items.drain(..) {
                        let article_id = source.article_id.clone();
                        let dest = source.dest.clone();
                        let site = crate::site_name(source.source_url.as_deref());
                        let mut meta_parts: Vec<String> = Vec::new();
                        if let Some(site) = site {
                            meta_parts.push(site);
                        }
                        if let Some(author) = source
                            .author
                            .as_deref()
                            .map(str::trim)
                            .filter(|a| !a.is_empty())
                        {
                            meta_parts.push(author.to_string());
                        }
                        meta_parts.push(crate::i18n::tf(
                            "第 {index} / {total} 张",
                            &[
                                ("index", format!("{}", source.index)),
                                ("total", format!("{}", source.total)),
                            ],
                        ));
                        let card = h_flex()
                            .id(format!("insp:source:{}:{}", source.article_id, source.dest))
                            .w_full()
                            .p(px(7.))
                            .gap(px(8.))
                            .rounded(px(crate::palette::RADIUS_CONTROL))
                            .bg(p.subtle)
                            .border_1()
                            .border_color(p.card_border)
                            .hover(|s| s.bg(alpha_mul(p.hover, 0.7)))
                            .items_center()
                            .cursor_pointer()
                            .child(
                                div()
                                    .relative()
                                    .w(px(52.))
                                    .h(px(40.))
                                    .flex_shrink_0()
                                    .rounded(px(6.))
                                    .bg(p.raised)
                                    .border_1()
                                    .border_color(p.card_border)
                                    .overflow_hidden()
                                    .children(thumb.map(|path| {
                                        crate::ui::widgets::asset_img(path.as_path())
                                            .size_full()
                                            .rounded(px(inner_border_radius(6.0, 1.0)))
                                            .object_fit(ObjectFit::Cover)
                                            .image_cache(&self.library.image_cache)
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(metrics::TEXT_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .text_ellipsis()
                                            .child(source.article_title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.text_tertiary)
                                            .text_ellipsis()
                                            .child(meta_parts.join(" · ")),
                                    ),
                            )
                            .child(icon_el(IconName::ArrowUpRight, 13., p.text_tertiary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_clip_image_at(article_id.clone(), dest.clone(), window, cx);
                            }));
                        cards = cards.child(card);
                    }
                    section = section.child(cards);
                }
            },
        }
        Some(section.into_any_element())
    }
}
