//! iCloud 照片只读外部源界面：权限引导卡、单行时间线工具栏与空/错误态。
//!
//! 网格与滚动完全由 `apple_timeline` 的虚拟行模型负责，这里只拼装页头与状态分支。

use super::*;
use fullfold_core::apple_photos::{ApplePhotosView, PhotoPermission};

/// 部分照片权限提示仅在 iCloud 照片源且系统授权为 Limited 时常驻显示。
pub(crate) fn apple_limited_hint_visible(is_apple: bool, permission: PhotoPermission) -> bool {
    is_apple && permission.is_limited()
}

impl AppView {
    pub(super) fn render_apple_gallery(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let phase = self.quiet.phase.clone();
        let unverified = self.apple_display_unverified()
            && !matches!(phase, QuietGalleryPhase::Error(_));
        let ready_readable = matches!(phase, QuietGalleryPhase::Ready(_))
            && self.quiet.apple.permission.can_read();
        let content: AnyElement = if unverified {
            let title = if self.quiet.apple.check_hint_delayed() {
                ""
            } else {
                crate::i18n::t("正在检查照片访问权限…")
            };
            quiet_center_state(0.0, IconName::Loader, title, "", &p, None).into_any_element()
        } else {
            match phase {
                QuietGalleryPhase::Loading => quiet_center_state(
                    0.0,
                    IconName::Loader,
                    crate::i18n::t("正在读取 iCloud 照片…"),
                    "",
                    &p,
                    None,
                )
                .into_any_element(),
                QuietGalleryPhase::Error(message) => {
                    let retry = text_button(
                        &p,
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
                    quiet_center_state(
                        0.0,
                        IconName::TriangleAlert,
                        crate::i18n::t("iCloud 照片暂时无法读取"),
                        message.as_str(),
                        &p,
                        Some(retry.into_any_element()),
                    )
                    .into_any_element()
                }
                QuietGalleryPhase::Ready(_) if self.quiet.apple.permission.can_read() => {
                    self.ensure_apple_imported_fresh();
                    self.ensure_apple_albums_fresh();
                    if self.quiet.flat.is_empty() {
                        self.apple_empty_state().into_any_element()
                    } else if self.quiet.apple.recently_added_only
                        && !self.quiet.apple.albums_loaded
                    {
                        if let Some(err) = self.quiet.apple.albums_error.clone() {
                            let retry_hover = self.hover_value("apple:album:retry");
                            let retry = text_button(
                                &p,
                                "apple:album:retry",
                                TextButtonKind::Secondary,
                                retry_hover,
                            )
                            .cursor_pointer()
                            .child(crate::i18n::t("重试"))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("apple:album:retry", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.request_apple_albums(true);
                                cx.notify();
                            }));
                            quiet_center_state(
                                0.0,
                                IconName::TriangleAlert,
                                crate::i18n::t("最近添加"),
                                err.as_str(),
                                &p,
                                Some(retry.into_any_element()),
                            )
                            .into_any_element()
                        } else {
                            quiet_center_state(
                                0.0,
                                IconName::Loader,
                                crate::i18n::t("正在读取「最近添加」…"),
                                "",
                                &p,
                                None,
                            )
                            .into_any_element()
                        }
                    } else {
                        self.render_apple_timeline(cx)
                    }
                }
                _ => self.render_apple_permission_guide(cx).into_any_element(),
            }
        };
        // 先让时间线在本次渲染内完成分组/布局与锚点恢复，页头/底栏/年月轨再读取同一帧状态。
        let (header, menu_overlay) = self.render_apple_header(window, cx);
        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .child(header)
            .child(content);
        if ready_readable && !unverified {
            body = body.child(self.render_apple_footer(window, cx));
        }
        if let Some(overlay) = menu_overlay {
            body = body.child(overlay);
        }
        body
    }

    /// 部分照片权限（限定访问）时信息栏顶部常驻提示：说明当前只显示获准照片，并可直达系统设置。
    pub(crate) fn apple_limited_access_hint(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let hover = self.hover_value("apple:limited-hint-manage");
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .pt(px(6.))
            .pb(px(10.))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.45))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("仅显示获准访问的照片。")),
            )
            .child(
                div()
                    .id("apple:limited-hint-manage")
                    .flex_shrink_0()
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.accent)
                    .bg(crate::palette::alpha_mul(p.hover, hover))
                    .hover(|s| s.bg(p.hover))
                    .child(crate::i18n::t("管理权限"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("apple:limited-hint-manage", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_apple_photos_settings(cx);
                    })),
            )
    }

    /// iCloud 照片权限引导卡（未决定 / 已拒绝 / 受限各态都给出明确下一步）。
    pub(super) fn render_apple_permission_guide(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let permission = self.quiet.apple.permission;
        let pending = self.quiet.apple.auth_pending;
        let blocked = matches!(
            permission,
            PhotoPermission::Denied | PhotoPermission::Restricted
        );
        let (title, detail) = if blocked {
            (
                crate::i18n::t("需要照片访问权限"),
                crate::i18n::t("请在系统设置里允许 Fullfold 访问照片，然后回到这里重新检查。"),
            )
        } else {
            (
                crate::i18n::t("只读浏览你的 iCloud 照片"),
                crate::i18n::t("连接后可在 Fullfold 里快速浏览照片与视频。"),
            )
        };
        let icon: AnyElement = if blocked {
            icon_el(IconName::TriangleAlert, 24., p.danger).into_any_element()
        } else {
            icloud_icon(24., p.text_secondary).into_any_element()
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
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon),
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
        if blocked {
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
                crate::i18n::t("连接 iCloud 照片")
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

    /// iCloud 照片空视图文案（全部为空 / 收藏为空分别提示）。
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
        quiet_center_state(0.0, IconName::Images, hint, detail, &p, None)
    }
}
