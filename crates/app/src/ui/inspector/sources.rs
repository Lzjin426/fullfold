//! 单图信息栏的剪藏出处，按文章计数，保留首个可跳转的配图位置。

use super::*;
use crate::api::{Item, ResolvedItemSource};
use crate::palette::inner_border_radius;

fn visible_articles(
    mut sources: Vec<ResolvedItemSource>,
    expanded: bool,
) -> (Vec<ResolvedItemSource>, usize) {
    let mut seen = std::collections::HashSet::new();
    sources.retain(|source| seen.insert(source.article_id.clone()));
    let remaining = sources.len().saturating_sub(1);
    if !expanded {
        sources.truncate(1);
    }
    (sources, remaining)
}

impl AppView {
    pub(super) fn render_inspector_sources(
        &mut self,
        item: &Item,
        window: &mut Window,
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
                    section = section
                        .child(section_label(crate::i18n::t("来自剪藏"), &p))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("正在读取出处…")),
                        );
                }
                Some(Err(error)) => {
                    section = section
                        .child(section_label(crate::i18n::t("来自剪藏"), &p))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.danger)
                                .child(crate::error_copy::humanize(&error)),
                        );
                }
                Some(Ok(list)) if list.is_empty() => {
                    section = section
                        .child(section_label(crate::i18n::t("来自剪藏"), &p))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("原剪藏已删除，或出处不属于当前资料库")),
                        );
                }
                Some(Ok(list)) => {
                    let open =
                        window.use_keyed_state(format!("insp:clips:{}", item.id), cx, |_, _| false);
                    let expanded = *open.read(cx);
                    let (articles, remaining) = visible_articles(list, expanded);
                    section = section.child(section_label(crate::i18n::t("来自剪藏"), &p));
                    for source in articles {
                        let thumb = source
                            .file_path
                            .as_deref()
                            .and_then(|path| self.clip_thumb_for(path, 256));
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
                                this.open_clip_image_at(
                                    article_id.clone(),
                                    dest.clone(),
                                    window,
                                    cx,
                                );
                            }));
                        section = section.child(card);
                    }
                    if remaining > 0 {
                        let label = if expanded {
                            crate::i18n::t("收起").to_string()
                        } else {
                            crate::i18n::tf("另有 {n} 篇剪藏", &[("n", remaining.to_string())])
                        };
                        section = section.child(
                            h_flex()
                                .id("insp:clips:toggle")
                                .h(px(metrics::CONTROL_CHIP))
                                .items_center()
                                .gap(px(metrics::SPACE_4))
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_secondary)
                                .hover(|s| s.text_color(p.text))
                                .cursor_pointer()
                                .child(icon_el(
                                    if expanded {
                                        IconName::ChevronUp
                                    } else {
                                        IconName::ChevronDown
                                    },
                                    metrics::ICON_INLINE,
                                    p.text_secondary,
                                ))
                                .child(label)
                                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                    open.update(cx, |value, _| *value = !*value);
                                    cx.notify();
                                })),
                        );
                    }
                }
            },
        }
        Some(section.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{ResolvedItemSource, visible_articles};

    fn source(id: &str, dest: &str) -> ResolvedItemSource {
        ResolvedItemSource {
            article_id: id.into(),
            dest: dest.into(),
            article_title: id.into(),
            author: None,
            source_url: None,
            added_at: 0,
            published_at: None,
            index: 1,
            total: 1,
            file_path: None,
        }
    }

    #[test]
    fn clip_cards_count_articles_and_preserve_original_jump_targets() {
        assert_eq!(visible_articles(vec![], false).1, 0);
        let mut list = vec![source("a", "first"), source("a", "second")];
        assert_eq!(visible_articles(list.clone(), false).1, 0);
        list.extend([source("b", "other"), source("c", "last")]);
        let (closed, extra) = visible_articles(list.clone(), false);
        assert_eq!(
            (closed.len(), extra, closed[0].dest.as_str()),
            (1, 2, "first")
        );
        let (open, extra) = visible_articles(list, true);
        assert_eq!(extra, 2);
        assert_eq!(
            open.iter()
                .map(|s| (s.article_id.as_str(), s.dest.as_str()))
                .collect::<Vec<_>>(),
            [("a", "first"), ("b", "other"), ("c", "last")]
        );
    }

    #[test]
    fn image_and_article_detail_share_publish_date_and_excerpt_fields() {
        for src in [
            include_str!("image_panel.rs"),
            include_str!("panel.rs"),
        ] {
            assert!(src.contains("发布于"));
            assert!(src.contains("摘要"));
        }
    }

    #[test]
    fn links_follow_actions_and_do_not_gate_more() {
        let panel = include_str!("image_panel.rs");
        let at = |needle| panel.find(needle).unwrap();
        assert!(at("self.render_image_actions(") < at("self.render_inspector_sources("));
        assert!(at("self.render_inspector_sources(") < at("self.render_folders_section("));
        assert!(!include_str!("meta_more.rs").contains("sources"));
    }
}
