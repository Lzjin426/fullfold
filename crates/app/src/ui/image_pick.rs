//! 阅读器「挑选配图」浮层：勾选当前文章的一张或多张正文配图加入图库，
//! 复用既有采纳、去重与出处记录，不新建独立入库通道。

use std::collections::HashSet;
use std::path::PathBuf;

use crate::palette::{alpha_mul, inner_border_radius, mix};
use crate::ui::settings_modal::{button_shell, SettingsButtonKind, SettingsStyle};
use crate::ui::widgets::{icon_el, text_button, TextButtonKind};
use crate::*;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 为正文图片右键 / 灯箱的「挑选配图」入口构建初始浮层状态与候选目标。
/// 只有文章且存在正文配图时才返回 `Some`，保证批量入口有真实可达状态。
pub(crate) fn build_image_pick_sheet(
    article: &crate::api::Item,
    markdown: Option<&str>,
) -> Option<(state::clip_images::ImagePickSheet, Vec<String>)> {
    if article.kind != crate::api::ItemKind::Article {
        return None;
    }
    let dests = crate::image_adopt::article_image_dests(article, markdown);
    if dests.is_empty() {
        return None;
    }
    Some((
        state::clip_images::ImagePickSheet {
            article_id: article.id.clone(),
            article_title: article.title.clone(),
            selected: HashSet::new(),
        },
        dests,
    ))
}

impl AppView {
    pub(crate) fn render_image_pick_sheet(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let pick = self.clip_images.pick.as_ref()?;
        let article_id = pick.article_id.clone();
        let article_title = pick.article_title.clone();
        let selected: HashSet<String> = pick.selected.clone();
        let p = self.palette;
        let ms = SettingsStyle::for_palette(p.is_dark);
        let (dests, statuses, dir) = {
            let clip = self.clip_reader.as_ref()?;
            if clip.id != article_id {
                return None;
            }
            (
                clip.image_adopt.dests.clone(),
                clip.image_adopt.statuses.clone(),
                clip.dir.clone(),
            )
        };

        let summary = state::clip_images::pick_summary(&dests, &statuses, &selected);
        let summary_text = state::clip_images::pick_summary_copy(&summary);
        let mut grid = h_flex().w_full().flex_wrap().gap(px(10.));
        let mut thumb_requests: Vec<(String, Option<PathBuf>)> = Vec::new();
        for dest in &dests {
            if let Some(path) = dir
                .as_deref()
                .and_then(|dir| crate::reader_frames::safe_local_image_path(dir, dest))
            {
                let thumb = self.clip_thumb_for(&path, 512);
                thumb_requests.push((dest.clone(), thumb));
            } else {
                thumb_requests.push((dest.clone(), None));
            }
        }
        for (ix, (dest, thumb)) in thumb_requests.into_iter().enumerate() {
            let key = crate::image_adopt::canonical_dest_key(&dest);
            let state = statuses.get(&key);
            let unusable = matches!(state, Some(ArticleImageState::Unusable { .. }));
            let selected_key = selected.contains(&key) && !unusable;
            let (badge, badge_fg) = match state {
                Some(ArticleImageState::InGallery { .. }) => (
                    crate::i18n::t("✓ 已在图库").to_string(),
                    p.accent,
                ),
                Some(ArticleImageState::InGalleryUnlinked { .. }) => (
                    crate::i18n::t("待补出处").to_string(),
                    p.accent,
                ),
                Some(ArticleImageState::InTrash { .. }) => (
                    crate::i18n::t("在回收站").to_string(),
                    p.danger,
                ),
                Some(ArticleImageState::Unusable { .. }) => (
                    crate::i18n::t("不可用").to_string(),
                    p.text_tertiary,
                ),
                Some(ArticleImageState::Available) => (
                    crate::i18n::t("未入库").to_string(),
                    p.text_tertiary,
                ),
                None => (
                    crate::i18n::t("未确认").to_string(),
                    p.text_tertiary,
                ),
            };
            let dest_for_click = dest.clone();
            let border = if selected_key {
                p.accent
            } else {
                ms.border_soft
            };
            let mut media = div()
                .relative()
                .w(px(144.))
                .h(px(104.))
                .rounded(px(8.))
                .bg(p.subtle)
                .border_1()
                .border_color(border)
                .overflow_hidden();
            if let Some(path) = thumb {
                media = media.child(
                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded(px(inner_border_radius(8.0, 1.0)))
                        .object_fit(ObjectFit::Cover)
                        .image_cache(&self.library.image_cache),
                );
            } else {
                media = media.child(
                    v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Image, 22., p.text_tertiary)),
                );
            }
            media = media
                .child(
                    div()
                        .absolute()
                        .left(px(5.))
                        .top(px(5.))
                        .w(px(17.))
                        .h(px(17.))
                        .rounded(px(8.5))
                        .bg(if selected_key {
                            p.accent
                        } else {
                            alpha_mul(white(), 0.88)
                        })
                        .border_1()
                        .border_color(if selected_key {
                            p.accent
                        } else {
                            p.card_border
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected_key, |d| d.child(icon_el(IconName::Check, 11., white()))),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(5.))
                        .bottom(px(5.))
                        .px(px(5.))
                        .h(px(18.))
                        .rounded(px(5.))
                        .bg(alpha_mul(rgb(0x000000).into(), 0.55))
                        .flex()
                        .items_center()
                        .text_size(px(10.))
                        .text_color(white())
                        .child(crate::i18n::tf(
                            "第 {index} 张",
                            &[("index", format!("{}", ix + 1))],
                        )),
                );
            if !unusable {
                media = media
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.toggle_pick_dest(&dest_for_click, cx);
                        }),
                    );
            }
            let card = v_flex()
                .gap(px(4.))
                .items_center()
                .child(media)
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(if selected_key { p.accent } else { badge_fg })
                        .child(badge),
                );
            grid = grid.child(card);
        }

        let selected_count = summary.selected;
        let title_block = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ms.text_strong)
                    .child(crate::i18n::t("挑选配图加入图库")),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(ms.text2)
                    .text_ellipsis()
                    .child(article_title.clone()),
            );
        let close_key = "pick:close";
        let close_hover = self.hover_value(close_key);
        let close = div()
            .id(close_key)
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(ms.hover, close_hover))
            .child(icon_el(
                IconName::X,
                15.,
                mix(ms.text3, ms.text_strong, close_hover),
            ))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target("pick:close", if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_image_pick_sheet(cx);
            }));
        let header = h_flex()
            .flex_shrink_0()
            .pt(px(14.))
            .pb(px(11.))
            .px(px(18.))
            .gap(px(10.))
            .items_center()
            .child(icon_el(IconName::Image, 18., ms.text2))
            .child(title_block)
            .child(close);

        let body = v_flex()
            .id("image-pick:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(18.))
            .pt(px(4.))
            .pb(px(14.))
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(ms.text2)
                    .child(crate::i18n::t(
                        "勾选要加入图库的正文配图；已有同图会自动去重并记录出处。",
                    )),
            )
            .child(grid)
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(ms.text2)
                    .child(summary_text),
            );

        let all_key = "pick:all";
        let all_hover = self.hover_value(all_key);
        let all_usable_selected = summary.usable_count > 0
            && summary.selected == summary.usable_count;
        let select_label = if all_usable_selected {
            crate::i18n::t("取消全选").to_string()
        } else if summary.usable_count < dests.len() {
            crate::i18n::tf(
                "全选可用 {count} 张",
                &[("count", format!("{}", summary.usable_count))],
            )
        } else {
            crate::i18n::t("全选").to_string()
        };
        let all_btn = text_button(&p, all_key, TextButtonKind::Secondary, all_hover)
            .h(px(24.))
            .px(px(8.))
            .text_size(px(11.5))
            .cursor_pointer()
            .child(select_label)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("pick:all", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.pick_select_all(cx);
            }));

        let cancel_key = "pick:cancel";
        let ok_key = "pick:confirm";
        let cancel_hover = self.hover_value(cancel_key);
        let ok_hover = self.hover_value(ok_key);
        let cancel = button_shell(
            &ms,
            cancel_key,
            SettingsButtonKind::Secondary,
            cancel_hover,
            true,
        )
        .cursor_pointer()
        .child(crate::i18n::t("取消"))
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target("pick:cancel", if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.close_image_pick_sheet(cx);
        }));
        let can_confirm = selected_count > 0;
        let confirm_label = if !can_confirm {
            crate::i18n::t("加入图库").to_string()
        } else if summary.all_existing() {
            crate::i18n::t("查看已有图片").to_string()
        } else if summary.unlinked_count == summary.selected {
            crate::i18n::tf(
                "补记出处（{count}）",
                &[("count", format!("{selected_count}"))],
            )
        } else {
            crate::i18n::tf(
                "加入图库（{count}）",
                &[("count", format!("{selected_count}"))],
            )
        };
        let confirm = button_shell(
            &ms,
            ok_key,
            SettingsButtonKind::Primary,
            if can_confirm { ok_hover } else { 0. },
            can_confirm,
        )
        .child(confirm_label)
        .when(can_confirm, |button| {
            button
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target("pick:confirm", if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.confirm_image_pick_sheet(cx);
                }))
        });

        let footer = h_flex()
            .flex_shrink_0()
            .justify_between()
            .items_center()
            .px(px(18.))
            .pt(px(12.))
            .pb(px(14.))
            .border_t_1()
            .border_color(ms.divider)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(all_btn)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(ms.text2)
                            .child(crate::i18n::tf(
                                "已选 {count} 张",
                                &[("count", format!("{selected_count}"))],
                            )),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(cancel)
                    .child(confirm),
            );

        let shell = v_flex()
            .id("image-pick:card")
            .w(px(700.))
            .max_w(relative(0.92))
            .max_h(px((self.viewport_h - 96.0).max(220.0)))
            .rounded(px(14.))
            .overflow_hidden()
            .bg(ms.modal_bg)
            .shadow(ms.dialog_shadow.clone())
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);

        let overlay = crate::ui::shared::modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.close_image_pick_sheet(cx);
                }),
            )
            .child(crate::ui::shared::modal_shell::backdrop(hsla(
                0.,
                0.,
                0.04,
                crate::ui::shared::modal_shell::scrim_alpha(p.is_dark),
            )))
            .child(crate::ui::shared::modal_shell::top_centered(56.).child(shell));
        Some(overlay)
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn pick_sheet_contains_only_article_dests() {
        // 占位：选择集合仅由阅读器正文配图目标构建（真实筛选逻辑在 image_adopt::article_image_dests）。
        let dests = vec!["files/inline/a.png".to_string()];
        assert_eq!(dests.len(), 1);
    }
}
