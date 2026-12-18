//! 剪藏配图视图的搜索、排序与按作者 / 网站 / 时间 / 文章筛选。

use super::*;
use crate::palette::Palette;

use crate::state::clip_images::ClipImageSort;
use gpui_kit::component::input::Input;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClipFilterKind {
    Author,
    Site,
    Year,
    Article,
}

impl AppView {
    pub(super) fn render_clip_images_controls(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut boxed = v_flex()
            .flex_shrink_0()
            .w_full()
            .px(px(16.))
            .pt(px(8.))
            .pb(px(6.))
            .gap(px(6.));

        let mut search_row = h_flex().w_full().gap(px(8.)).items_center();
        if let Some(search) = self.clip_images.search.clone() {
            search_row = search_row.child(
                h_flex()
                    .flex_1()
                    .min_w(px(200.))
                    .h(px(32.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.card_border)
                    .items_center()
                    .child(icon_el(IconName::Search, 14., p.text_tertiary))
                    .child(Input::new(&search).appearance(false)),
            );
        }
        let mut sort_row = h_flex().gap(px(2.)).items_center();
        for sort in ClipImageSort::ALL {
            let selected = self.clip_images.sort == sort;
            let key = format!("clip-img:sort:{}", sort.label());
            let hover = self.hover_value(&key);
            let hover_key = key.clone();
            sort_row = sort_row.child(
                div()
                    .id(key)
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(if selected {
                        p.active
                    } else {
                        alpha_mul(p.hover, hover)
                    })
                    .text_size(px(11.5))
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if selected {
                        p.text
                    } else {
                        mix(p.text_secondary, p.text, hover)
                    })
                    .child(sort.label())
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.clip_images.sort != sort {
                            this.clip_images.sort = sort;
                            cx.notify();
                        }
                    })),
            );
        }
        search_row = search_row.child(sort_row);
        boxed = boxed.child(search_row);

        let authors = self.clip_images.authors();
        if authors.len() > 1 {
            let options = authors
                .iter()
                .map(|a| (a.clone(), short_filter_label(a)))
                .collect();
            boxed = boxed.child(self.clip_filter_row(
                ClipFilterKind::Author,
                crate::i18n::t("作者"),
                "clip-filter-authors",
                self.clip_images.author.clone(),
                options,
                p,
                cx,
            ));
        }
        let sites = self.clip_images.sites();
        if sites.len() > 1 {
            let options = sites.iter().map(|s| (s.clone(), s.clone())).collect();
            boxed = boxed.child(self.clip_filter_row(
                ClipFilterKind::Site,
                crate::i18n::t("网站"),
                "clip-filter-sites",
                self.clip_images.site.clone(),
                options,
                p,
                cx,
            ));
        }
        let years = self.clip_images.years();
        let year_value = self.clip_images.year.map(|y| y.to_string());
        if years.len() > 1 || year_value.is_some() {
            let options = years
                .iter()
                .map(|y| (y.to_string(), format!("{y}")))
                .collect();
            boxed = boxed.child(self.clip_filter_row(
                ClipFilterKind::Year,
                crate::i18n::t("时间"),
                "clip-filter-years",
                year_value,
                options,
                p,
                cx,
            ));
        }
        let articles = self.clip_images.articles();
        if articles.len() > 1 {
            let options = articles
                .iter()
                .map(|(id, title)| (id.clone(), short_filter_label(title)))
                .collect();
            boxed = boxed.child(self.clip_filter_row(
                ClipFilterKind::Article,
                crate::i18n::t("文章"),
                "clip-filter-articles",
                self.clip_images.article.clone(),
                options,
                p,
                cx,
            ));
        }
        boxed
    }

    fn clip_filter_row(
        &self,
        kind: ClipFilterKind,
        label: &str,
        row_id: &str,
        current: Option<String>,
        options: Vec<(String, String)>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut row = h_flex()
            .id(row_id.to_string())
            .w_full()
            .gap(px(4.))
            .items_center()
            .overflow_x_scroll();
        row = row.child(
            div()
                .flex_shrink_0()
                .pr(px(4.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child(label.to_string()),
        );
        row = row.child(self.clip_filter_chip(
            &format!("{row_id}:all"),
            crate::i18n::t("全部"),
            current.is_none(),
            p,
            cx,
            move |this, _| set_clip_filter(this, kind, None),
        ));
        for (value, text) in options {
            let selected = current.as_deref() == Some(value.as_str());
            let key = format!("{row_id}:{value}");
            let value_for_click = value.clone();
            row = row.child(self.clip_filter_chip(
                &key,
                &text,
                selected,
                p,
                cx,
                move |this, _| {
                    let next = if selected {
                        None
                    } else {
                        Some(value_for_click.clone())
                    };
                    set_clip_filter(this, kind, next);
                },
            ));
        }
        row
    }

    fn clip_filter_chip(
        &self,
        key: &str,
        label: &str,
        selected: bool,
        p: &Palette,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
    ) -> Stateful<Div> {
        let hover = self.hover_value(key);
        let key_s = key.to_string();
        div()
            .id(key_s.clone())
            .h(px(22.))
            .px(px(8.))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CHIP))
            .flex()
            .items_center()
            .cursor_pointer()
            .bg(if selected {
                p.active
            } else {
                alpha_mul(p.hover, hover)
            })
            .text_size(px(11.))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if selected {
                p.text
            } else {
                mix(p.text_secondary, p.text, hover)
            })
            .child(label.to_string())
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key_s, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                on_click(this, cx);
                cx.notify();
            }))
    }
}

fn set_clip_filter(this: &mut AppView, kind: ClipFilterKind, value: Option<String>) {
    match kind {
        ClipFilterKind::Author => this.clip_images.author = value,
        ClipFilterKind::Site => this.clip_images.site = value,
        ClipFilterKind::Year => this.clip_images.year = value.and_then(|v| v.parse().ok()),
        ClipFilterKind::Article => this.clip_images.article = value,
    }
    let removed = this.prune_hidden_clip_selection();
    if removed > 0 {
        this.show_notice(crate::i18n::tf(
            "已清除 {count} 张不在当前筛选内的选择",
            &[("count", format!("{removed}"))],
        ));
    }
}

fn short_filter_label(label: &str) -> String {
    let count = label.chars().count();
    if count <= 16 {
        return label.to_string();
    }
    let mut out: String = label.chars().take(16).collect();
    out.push('…');
    out
}
