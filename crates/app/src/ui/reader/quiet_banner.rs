//! 阅读器顶部 Quiet 提示条：默认完全隐藏，只在需要用户处理时浮出。

use super::*;

/// 阅读器顶部提示条的类型；`Hidden` 表示完全不渲染。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuietBannerKind {
    Hidden,
    Lost,
    Pending,
    Remote,
}

/// 提示条的唯一决策：双向同步关闭时，无论失联 / 待重试 / 远端新改动都返回 `Hidden`，
/// 单向导出不产生任何同步提示。
pub(crate) fn quiet_banner_kind(
    two_way_sync: bool,
    lost: bool,
    pending: usize,
    remote_visible: bool,
) -> QuietBannerKind {
    if !two_way_sync {
        return QuietBannerKind::Hidden;
    }
    if lost {
        QuietBannerKind::Lost
    } else if pending > 0 {
        QuietBannerKind::Pending
    } else if remote_visible {
        QuietBannerKind::Remote
    } else {
        QuietBannerKind::Hidden
    }
}

impl AppView {
    /// 失联 → 错误条；批注推送失败 → 重试条；Quiet 有新改动 → 更新提示条。
    /// 其余情况返回 `None`，阅读区保持 100% 纯净。
    pub(super) fn render_quiet_banner(
        &self,
        item: &Item,
        weak: WeakEntity<AppView>,
    ) -> Option<AnyElement> {
        let doc = item.quiet_doc.clone()?;
        let p = self.palette;
        let lost = self.quiet_integration.quiet_lost.contains(&item.id);
        let pending = doc.pending.len();
        let remote_rev = doc.pending_remote_rev.clone();
        let remote_visible = !remote_rev.is_empty()
            && self
                .quiet_integration
                .quiet_remote_dismissed
                .get(&item.id)
                != Some(&remote_rev);
        if quiet_banner_kind(
            crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED,
            lost,
            pending,
            remote_visible,
        ) == QuietBannerKind::Hidden
        {
            return None;
        }
        let amber = crate::palette::warning_fg(p.is_dark);
        if lost {
            let relink_id = item.id.clone();
            let unlink_id = item.id.clone();
            let relink_h = self.hover_value("rp:quiet-relink");
            let unlink_h = self.hover_value("rp:quiet-unlink");
            return Some(
                h_flex()
                    .mt(px(4.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(crate::palette::warning_soft(p.is_dark))
                    .gap(px(4.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(amber)
                            .child(crate::i18n::t("Quiet 文档已失联（被删除或改名）")),
                    )
                    .child(
                        text_button(
                            &p,
                            "rp:quiet-relink",
                            TextButtonKind::Secondary,
                            relink_h,
                        )
                        .h(px(22.))
                        .px(px(8.))
                        .cursor_pointer()
                        .child(crate::i18n::t("重新关联"))
                        .on_hover(super::head_block::reader_head_hover_listener(weak.clone(), |this, h: &bool, _, cx| {
                            this.set_hover_target("rp:quiet-relink", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, window, cx| {
                            this.open_quiet_export_dialog(vec![relink_id.clone()], window, cx);
                            this.begin_quiet_relink(cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        text_button(
                            &p,
                            "rp:quiet-unlink",
                            TextButtonKind::Secondary,
                            unlink_h,
                        )
                        .h(px(22.))
                        .px(px(8.))
                        .cursor_pointer()
                        .child(crate::i18n::t("解除关联"))
                        .on_hover(super::head_block::reader_head_hover_listener(weak.clone(), |this, h: &bool, _, cx| {
                            this.set_hover_target("rp:quiet-unlink", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::QuietUnlink {
                                id: unlink_id.clone(),
                            });
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
            );
        }
        if pending > 0 {
            let retry_id = item.id.clone();
            let versions_id = item.id.clone();
            let retry_h = self.hover_value("rp:quiet-retry");
            let versions_h = self.hover_value("rp:quiet-versions");
            return Some(
                h_flex()
                    .mt(px(4.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(crate::palette::warning_soft(p.is_dark))
                    .gap(px(6.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(amber)
                            .child(crate::i18n::tf("{pending} 条批注未能同步到 Quiet", &[("pending", format!("{}", pending))])),
                    )
                    .child(
                        text_button(&p, "rp:quiet-retry", TextButtonKind::Secondary, retry_h)
                            .h(px(22.))
                            .px(px(8.))
                            .cursor_pointer()
                            .child(crate::i18n::t("重试"))
                            .on_hover(super::head_block::reader_head_hover_listener(weak.clone(), |this, h: &bool, _, cx| {
                                this.set_hover_target("rp:quiet-retry", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                                this.bg.send(Job::QuietPushNotes {
                                    id: retry_id.clone(),
                                    enqueue: Vec::new(),
                                });
                                this.show_notice(crate::i18n::t("正在重试推送批注…").into());
                                cx.notify();
                            })),
                    )
                    .child(
                        text_button(
                            &p,
                            "rp:quiet-versions",
                            TextButtonKind::Secondary,
                            versions_h,
                        )
                        .h(px(22.))
                        .px(px(8.))
                        .cursor_pointer()
                        .child(crate::i18n::t("版本历史"))
                        .on_hover(super::head_block::reader_head_hover_listener(weak.clone(), |this, h: &bool, _, cx| {
                            this.set_hover_target("rp:quiet-versions", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, window, cx| {
                            this.open_quiet_versions(versions_id.clone(), window, cx);
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
            );
        }
        let apply_id = item.id.clone();
        let applying = self
            .quiet_integration
            .quiet_applying_id
            .as_ref()
            == Some(&item.id);
        let versions_id = item.id.clone();
        let dismiss_id = item.id.clone();
        let dismiss_rev = remote_rev.clone();
        let apply_h = if applying {
            0.0
        } else {
            self.hover_value("rp:quiet-apply")
        };
        let versions_h = self.hover_value("rp:quiet-remote-versions");
        let dismiss_h = self.hover_value("rp:quiet-dismiss");
        let mut apply_btn = text_button(&p, "rp:quiet-apply", TextButtonKind::Primary, apply_h)
            .h(px(22.))
            .px(px(8.))
            .child(if applying { crate::i18n::t("更新中…") } else { crate::i18n::t("更新到本文") });
        if applying {
            apply_btn = apply_btn
                .bg(p.hover)
                .border_color(p.hover)
                .text_color(p.text_tertiary);
        } else {
            apply_btn = apply_btn
                .cursor_pointer()
                .on_hover(super::head_block::reader_head_hover_listener(weak.clone(), |this, h: &bool, _, cx| {
                    this.set_hover_target("rp:quiet-apply", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                    if this.quiet_integration.quiet_applying_id.as_ref() == Some(&apply_id) {
                        return;
                    }
                    this.quiet_integration.quiet_applying_id = Some(apply_id.clone());
                    this.bg.send(Job::QuietApplyRemote {
                        id: apply_id.clone(),
                    });
                    this.show_notice(crate::i18n::t("正在把 Quiet 最新内容更新到本文…").into());
                    this.notify_reader_text_view(cx);
                    cx.notify();
                }));
        }
        Some(
            h_flex()
                .mt(px(4.))
                .px(px(10.))
                .py(px(4.))
                .rounded(px(crate::palette::RADIUS_CONTROL))
                .bg(p.accent_soft)
                .gap(px(6.))
                .items_center()
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.accent)
                        .child(crate::i18n::t("Quiet 中有新改动")),
                )
                .child(apply_btn)
                .child(
                    text_button(
                        &p,
                        "rp:quiet-remote-versions",
                        TextButtonKind::Secondary,
                        versions_h,
                    )
                    .h(px(22.))
                    .px(px(8.))
                    .cursor_pointer()
                    .child(crate::i18n::t("查看版本"))
                    .on_hover(super::head_block::reader_head_hover_listener(weak.clone(), |this, h: &bool, _, cx| {
                        this.set_hover_target(
                            "rp:quiet-remote-versions",
                            if *h { 1. } else { 0. },
                        );
                        cx.notify();
                    }))
                    .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, window, cx| {
                        this.open_quiet_versions(versions_id.clone(), window, cx);
                        cx.notify();
                    })),
                )
                .child(
                    text_button(
                        &p,
                        "rp:quiet-dismiss",
                        TextButtonKind::Secondary,
                        dismiss_h,
                    )
                    .h(px(22.))
                    .px(px(8.))
                    .cursor_pointer()
                    .child(crate::i18n::t("忽略/稍后"))
                    .on_hover(super::head_block::reader_head_hover_listener(weak.clone(), |this, h: &bool, _, cx| {
                        this.set_hover_target("rp:quiet-dismiss", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                        this.quiet_integration
                            .quiet_remote_dismissed
                            .insert(dismiss_id.clone(), dismiss_rev.clone());
                        this.notify_reader_text_view(cx);
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }
}
