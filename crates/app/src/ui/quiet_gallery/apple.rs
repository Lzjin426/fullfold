//! Apple / iCloud 照片只读外部源界面：权限引导卡、全部/收藏视图切换与受限提示。

use super::*;
use fullfold_core::apple_photos::{ApplePhotosView, PhotoPermission};

impl AppView {
    pub(super) fn render_apple_gallery(&mut self, cx: &mut Context<Self>) -> Div {
        let mut body = v_flex().flex_1().min_h(px(0.));
        match &self.quiet.phase {
            QuietGalleryPhase::Loading => body.child(quiet_center_state(
                IconName::Loader,
                crate::i18n::t("正在读取 Apple 照片…"),
                "",
                &self.palette,
            )),
            QuietGalleryPhase::Error(message) => {
                let retry = text_button(
                    &self.palette,
                    "apple:retry-read",
                    TextButtonKind::Secondary,
                    self.hover_value("apple:retry-read"),
                )
                .cursor_pointer()
                .child(crate::i18n::t("重新读取"))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target("apple:retry-read", if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.refresh_apple_photos_status(cx);
                }));
                body.child(
                    quiet_center_state(
                        IconName::TriangleAlert,
                        crate::i18n::t("Apple 照片暂时无法读取"),
                        message,
                        &self.palette,
                    )
                    .child(retry),
                )
            }
            QuietGalleryPhase::Ready(_) if self.quiet.apple.permission.can_read() => {
                body = body.child(self.render_apple_view_bar(cx));
                if self.quiet.flat.is_empty() {
                    body.child(self.apple_empty_state())
                } else {
                    body.child(self.render_quiet_grid(cx))
                }
            }
            _ => body.child(self.render_apple_permission_guide(cx)),
        }
    }

    /// Apple 照片权限引导卡（未决定 / 已拒绝 / 受限各态都给出明确下一步）。
    pub(super) fn render_apple_permission_guide(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let permission = self.quiet.apple.permission;
        let pending = self.quiet.apple.auth_pending;
        let (icon, title, detail) = match permission {
            PhotoPermission::NotDetermined => (
                IconName::Images,
                crate::i18n::t("只读浏览你的 Apple / iCloud 照片"),
                crate::i18n::t("连接后可在 Fullfold 里快速浏览照片与视频。"),
            ),
            PhotoPermission::Denied | PhotoPermission::Restricted => (
                IconName::TriangleAlert,
                crate::i18n::t("需要照片访问权限"),
                crate::i18n::t("请在系统设置里允许 Fullfold 访问照片，然后回到这里重新检查。"),
            ),
            _ => (
                IconName::Images,
                crate::i18n::t("只读浏览你的 Apple / iCloud 照片"),
                crate::i18n::t("连接后可在 Fullfold 里快速浏览照片与视频。"),
            ),
        };
        let mut card = v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .px(px(24.))
            .child(
                div()
                    .w(px(52.))
                    .h(px(52.))
                    .rounded(px(14.))
                    .bg(crate::palette::alpha_mul(p.accent, 0.10))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_el(icon, 26., p.accent)),
            )
            .child(
                div()
                    .text_size(px(metrics::TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(430.))
                    .text_size(px(metrics::TEXT_CAPTION))
                    .line_height(relative(metrics::LH_BODY))
                    .text_color(p.text_tertiary)
                    .text_center()
                    .child(detail),
            );
        let mut actions = h_flex().gap(px(8.)).items_center();
        if matches!(
            permission,
            PhotoPermission::Denied | PhotoPermission::Restricted
        ) {
            let open_hover = self.hover_value("apple:open-settings");
            actions = actions.child(
                text_button(&p, "apple:open-settings", TextButtonKind::Primary, open_hover)
                    .cursor_pointer()
                    .child(crate::i18n::t("前往系统设置开启"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("apple:open-settings", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.open_apple_photos_settings(cx);
                    })),
            );
            let recheck_hover = self.hover_value("apple:recheck");
            actions = actions.child(
                text_button(&p, "apple:recheck", TextButtonKind::Secondary, recheck_hover)
                    .cursor_pointer()
                    .child(crate::i18n::t("重新检查"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("apple:recheck", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.refresh_apple_photos_status(cx);
                    })),
            );
        } else {
            let connect_hover = self.hover_value("apple:connect");
            let label = if pending {
                crate::i18n::t("等待授权…")
            } else {
                crate::i18n::t("连接 Apple 照片")
            };
            actions = actions.child(
                text_button(&p, "apple:connect", TextButtonKind::Primary, connect_hover)
                    .cursor_pointer()
                    .when(pending, |d| d.opacity(0.6))
                    .child(label)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("apple:connect", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.request_apple_photos_permission(cx);
                    })),
            );
        }
        card = card.child(actions).child(
            div()
                .max_w(px(400.))
                .text_size(px(11.))
                .text_color(p.text_tertiary)
                .text_center()
                .child(crate::i18n::t("Fullfold 只读取照片库，不会修改或删除原相册。")),
        );
        card
    }

    /// Apple 源顶部固定视图条：全部照片 / 个人收藏（真实计数）+ 受限访问提示。
    pub(super) fn render_apple_view_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let (all_count, fav_count) = self.quiet.apple_view_counts();
        let current = self.quiet.apple.view;
        let all_hover = self.hover_value("apple:view-all");
        let fav_hover = self.hover_value("apple:view-fav");
        let mut bar = h_flex()
            .flex_shrink_0()
            .h(px(46.))
            .px(px(crate::GRID_PAD_X))
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .h(px(34.))
                    .px(px(3.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(crate::palette::alpha_mul(p.subtle, 0.7))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child({
                        let active = current == ApplePhotosView::All;
                        let mut tab = div()
                            .id("apple:view-all")
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(p.raised))
                            .when(!active, |d| {
                                d.bg(crate::palette::alpha_mul(p.hover, all_hover))
                            })
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active { p.text } else { p.text_secondary })
                                    .child(crate::i18n::t("全部照片")),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(format!("{all_count}")),
                            );
                        if !active {
                            tab = tab
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("apple:view-all", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.switch_apple_view(ApplePhotosView::All, cx);
                                }));
                        }
                        tab
                    })
                    .child({
                        let active = current == ApplePhotosView::Favorites;
                        let mut tab = div()
                            .id("apple:view-fav")
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(p.raised))
                            .when(!active, |d| {
                                d.bg(crate::palette::alpha_mul(p.hover, fav_hover))
                            })
                            .child(icon_el(
                                IconName::Heart,
                                12.,
                                if active { p.accent } else { p.text_tertiary },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active { p.text } else { p.text_secondary })
                                    .child(crate::i18n::t("个人收藏")),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(format!("{fav_count}")),
                            );
                        if !active {
                            tab = tab
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("apple:view-fav", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.switch_apple_view(ApplePhotosView::Favorites, cx);
                                }));
                        }
                        tab
                    }),
            );
        if self.quiet.apple.permission.is_limited() {
            let manage_hover = self.hover_value("apple:manage-limited");
            bar = bar.child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .justify_end()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("你目前只允许 Fullfold 访问部分照片")),
                    )
                    .child(
                        text_button(
                            &p,
                            "apple:manage-limited",
                            TextButtonKind::Secondary,
                            manage_hover,
                        )
                        .cursor_pointer()
                        .child(crate::i18n::t("管理可访问照片"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "apple:manage-limited",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_apple_photos_settings(cx);
                        })),
                    ),
            );
        }
        bar
    }

    /// Apple 源空视图文案（全部为空 / 收藏为空分别提示）。
    pub(super) fn apple_empty_state(&self) -> Div {
        let p = self.palette;
        let (hint, detail) = match self.quiet.apple.view {
            ApplePhotosView::All if self.quiet.apple.permission.is_limited() => (
                crate::i18n::t("当前授权范围内没有照片"),
                crate::i18n::t("你目前只允许 Fullfold 访问部分照片"),
            ),
            ApplePhotosView::Favorites => (
                crate::i18n::t("还没有收藏的照片"),
                crate::i18n::t("在照片 App 里添加收藏后，点右上角刷新。"),
            ),
            ApplePhotosView::All => (
                crate::i18n::t("照片库里还没有可浏览的照片"),
                crate::i18n::t("请确认照片位于这台 Mac 的系统照片图库，再点右上角刷新。"),
            ),
        };
        quiet_center_state(IconName::Images, hint, detail, &p)
    }
}
