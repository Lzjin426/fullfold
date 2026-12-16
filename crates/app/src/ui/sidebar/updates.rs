//! Sidebar update and release-note cards.

use super::*;

/// 更新卡单行：置顶条用主题蓝加粗，其余沿用次级文字色。
fn whats_new_row(p: &crate::palette::Palette, title: &'static str, featured: bool) -> Div {
    let (bullet, text, weight) = if featured {
        (p.accent, p.accent, FontWeight::BOLD)
    } else {
        (p.text_tertiary, p.text_secondary, FontWeight::MEDIUM)
    };
    h_flex()
        .w_full()
        .min_w(px(0.))
        .flex_shrink_0()
        .items_start()
        .gap(px(6.))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(metrics::TEXT_CAPTION))
                .line_height(relative(metrics::LH_BODY))
                .text_color(bullet)
                .child("·"),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .text_size(px(metrics::TEXT_CAPTION))
                        .font_weight(weight)
                        .line_height(relative(metrics::LH_BODY))
                        .text_color(text)
                        .child(title),
                ),
        )
}

impl AppView {
    /// 侧栏底部「新版本亮点」卡片：内嵌、可滚动、带底部渐隐，绝不遮挡正文。
    pub(super) fn render_whats_new_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let release = crate::whats_new::current_release();
        let version = release
            .map(|release| release.version)
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        let close_hover = self.hover_value("whatsnew:close");
        // 最高占侧栏 46%，长清单在卡内滚动，导航区自动让出高度。
        let max_h = (self.viewport_h * 0.46).clamp(190.0, 340.0);
        let scroll = self.updates.whats_new_scroll.clone();
        // 首次渲染时 max_offset 还没测量到，延后一帧通知，按真实高度决定是否渐变。
        if release.is_some() && !self.updates.whats_new_measured {
            self.updates.whats_new_measured = true;
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        let fade = release.is_some()
            && crate::whats_new::fade_visible(
                f32::from(scroll.max_offset().y),
                f32::from(scroll.offset().y),
            );

        let mut list = v_flex()
            .id("whatsnew-scroll")
            .flex_1()
            .min_w(px(0.))
            .w_full()
            .min_h(px(0.))
            .gap(px(8.))
            .pr(px(4.))
            .overflow_y_scroll()
            .track_scroll(&scroll);
        if let Some(release) = release {
            // 新版卡片用独立摘要（前 4 条主题蓝加粗、中间浅分割线、其余次级色）；
            // 旧版本没有摘要时回退到完整亮点标题。只列标题、不设条数上限，超长在卡内滚动。
            if let Some(card_items) = release.card {
                let mut seen_featured = false;
                let mut divider_inserted = false;
                for item in card_items {
                    if !item.featured && seen_featured && !divider_inserted {
                        list = list.child(
                            div()
                                .flex_shrink_0()
                                .h(px(1.))
                                .w_full()
                                .bg(alpha_mul(p.divider, 0.7)),
                        );
                        divider_inserted = true;
                    }
                    seen_featured |= item.featured;
                    list = list.child(whats_new_row(&p, crate::i18n::t(item.title), item.featured));
                }
            } else {
                for highlight in release.highlights {
                    list = list.child(whats_new_row(&p, crate::i18n::t(highlight.title), false));
                }
            }
        }

        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden();
        if release.is_some() {
            body = body.child(list).vertical_scrollbar(&scroll);
            if fade {
                body = body.child(
                    div()
                        .absolute()
                        .left_0()
                        .right(px(8.))
                        .bottom_0()
                        .h(px(24.))
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(alpha_mul(p.raised, 0.0), 0.0),
                            linear_color_stop(p.raised, 1.0),
                        )),
                );
            }
        } else {
            // 手动唤出但当前版本还没登记亮点：给一句轻提示，不能点完毫无反馈。
            body = body.child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .line_height(relative(metrics::LH_BODY))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("这一版还没有整理更新亮点。")),
            );
        }

        // 底部固定入口：不随清单滚动；点击直达设置 → 关于并展开对应版本的完整历史。
        let mut footer: Option<Div> = None;
        if let Some(release) = release {
            let all_hover = self.hover_value("whatsnew:all");
            let history_version = release.version;
            footer = Some(
                v_flex()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .child(
                        div()
                            .h(px(1.))
                            .w_full()
                            .bg(alpha_mul(p.divider, 0.7)),
                    )
                    .child(
                        h_flex()
                            .id("whatsnew:all")
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .pr(px(4.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .text_size(px(metrics::TEXT_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .line_height(relative(metrics::LH_BODY))
                                    .text_color(mix(p.text_secondary, p.text, all_hover))
                                    .child(crate::i18n::tf(
                                        "查看全部 {} 项更新",
                                        &[("0", release.update_count().to_string())],
                                    )),
                            )
                            .child(icon_el(
                                IconName::ChevronRight,
                                metrics::ICON_INLINE,
                                mix(p.text_tertiary, p.text, all_hover),
                            ))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("whatsnew:all", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_release_history(history_version, cx);
                            })),
                    ),
            );
        }

        let mut card = v_flex()
            .mx(px(10.))
            .my(px(6.))
            .p(px(10.))
            .pb(px(8.))
            .gap(px(6.))
            .max_h(px(max_h))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.card_border)
            .shadow(card_shadow(p.is_dark))
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(metrics::TEXT_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(if release.is_some() {
                                crate::i18n::tf("新版本 v{}", &[("0", format!("{}", version))])
                            } else {
                                crate::i18n::t("版本更新").to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("whatsnew:close")
                            .w(px(22.))
                            .h(px(22.))
                            .flex_shrink_0()
                            .rounded(px(crate::palette::RADIUS_CONTROL))
                            .bg(alpha_mul(p.hover, close_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::X,
                                metrics::ICON_INLINE,
                                mix(p.text_tertiary, p.text, close_hover),
                            ))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("whatsnew:close", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.dismiss_whats_new(cx);
                            })),
                    ),
            )
            .child(body);
        if let Some(footer) = footer {
            card = card.child(footer);
        }
        card
    }

    /// 从更新卡底部「查看全部 N 项更新」直达设置 → 关于，并展开对应版本的完整历史。
    pub(super) fn open_release_history(&mut self, version: &'static str, cx: &mut Context<Self>) {
        self.updates.version_history_open = Some(version);
        self.open_settings(crate::ui::settings_modal::SettingsTab::About, cx);
    }
}
