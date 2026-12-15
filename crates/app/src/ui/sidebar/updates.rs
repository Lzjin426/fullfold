//! Sidebar update and release-note cards.

use super::*;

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
            .min_h(px(0.))
            .gap(px(8.))
            .pr(px(4.))
            .overflow_y_scroll()
            .track_scroll(&scroll);
        if let Some(release) = release {
            // 更新卡只列标题、不设条数上限，超长在卡内滚动；完整说明留在设置里的版本历史。
            for highlight in release.highlights {
                list = list.child(
                    h_flex()
                        .items_start()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .line_height(relative(metrics::LH_BODY))
                                .text_color(p.text_tertiary)
                                .child("·"),
                        )
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(relative(metrics::LH_BODY))
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t(highlight.title)),
                        ),
                );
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

        v_flex()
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
            .child(body)
    }
}
