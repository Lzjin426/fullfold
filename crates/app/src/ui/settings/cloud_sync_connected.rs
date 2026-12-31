//! 设置 → 云同步：已连接 Dashboard（图库头部、管理连接、状态卡、开关与摘要）。

use fullfold_core::CloudSyncAction;
use crate::palette::alpha_mul;
use crate::state::cloud_sync::{CloudSyncErrorCategory, CloudSyncMergeOutcome};

use super::cloud_sync::*;
use super::cloud_sync_status::{CloudStatusAction, CloudStatusTone};
use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn render_cloud_connected(
        &mut self,
        s: &SettingsStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(profile) = self.cloud_sync.profile.clone() else {
            return cloud_page_stack().child(cloud_note(s, ct("尚未连接云端图库。")));
        };
        let p = self.palette;
        let (lib_name, _) = match self.lib.as_ref() {
            Some(info) => (info.name.clone(), info.id.clone()),
            None => (ct("当前图库"), String::new()),
        };
        let active = self.cloud_sync.active_target.is_some();
        let restoring = self.cloud_sync.credential_restoring && !active;
        let needs_auth = profile.last_error == Some(CloudSyncErrorCategory::NeedsAuth);
        let paused = !active || needs_auth;
        let location = cloud_remote_location(
            profile.provider,
            &profile.endpoint,
            &profile.bucket,
            &profile.region,
            &profile.prefix,
        );
        let now_ms = cloud_now_ms();
        let status = self.cloud_dashboard_status(&profile, now_ms);
        let pending_count = self.cloud_sync.status.pending_changes;
        let pending_expanded = self.cloud_sync.pending_expanded;
        let manage_open = self.cloud_sync.manage_open;
        let confirm_change = self.cloud_sync.confirm_change_account;
        let confirm_disconnect = self.cloud_sync.confirm_disconnect;
        let confirm_disable_secure = self.cloud_sync.confirm_disable_secure;
        let credential_saving = self.cloud_sync.credential_saving;
        let credential_deleting = self.cloud_sync.credential_deleting;
        let credential_error = self.cloud_sync.credential_error.clone();
        if profile.last_error == Some(CloudSyncErrorCategory::RateLimited)
            && let Some(until) = profile.retry_after_until_ms
            && until > now_ms
            && !self.cloud_sync.run.pending
        {
            let delay = std::time::Duration::from_millis(
                ((until - now_ms) as u64).min(1000) + 20,
            );
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }

        let mut rows: Vec<Div> = Vec::new();
        let manage_id = "set:conn:cloud:manage";
        let header = h_flex()
            .w_full()
            .items_center()
            .gap(px(10.))
            .child(cloud_icon_tile(&p, s, IconName::Cloud, 38.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(ctf(
                                "{} · {}",
                                &[
                                    ("0", lib_name.clone()),
                                    ("1", if paused { ct("已暂停") } else { ct("已连接") }),
                                ],
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(location.clone()),
                    ),
            )
            .child(
                self.cloud_hover_button(
                    s,
                    manage_id,
                    SettingsButtonKind::Ghost,
                    ct("管理连接"),
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync.manage_open = !this.cloud_sync.manage_open;
                    cx.notify();
                })),
            );
        rows.push(header);

        if manage_open {
            let change_id = "set:conn:cloud:change-account";
            let disconnect_id = "set:conn:cloud:disconnect";
            let collapse_id = "set:conn:cloud:manage-collapse";
            rows.push(
                cloud_surface(s)
                    .px(px(12.))
                    .py(px(10.))
                    .gap(px(6.))
                    .child(cloud_strong(s, ct("管理连接")))
                    .child(cloud_note(s, location))
                    .child(cloud_note(
                        s,
                        ctf("云端图库 · {}", &[("0", lib_name.clone())]),
                    ))
                    .child(cloud_note(
                        s,
                        ct("更换账号或断开都会清除本机授权。已有内容保留，未上传的改动留在本机。"),
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    change_id,
                                    SettingsButtonKind::Secondary,
                                    ct("更换连接账号"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync.confirm_change_account = true;
                                    this.cloud_sync.confirm_disconnect = false;
                                    this.cloud_sync.confirm_action = None;
                                    cx.notify();
                                })),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    disconnect_id,
                                    SettingsButtonKind::Danger,
                                    ct("断开连接"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync.confirm_disconnect = true;
                                    this.cloud_sync.confirm_change_account = false;
                                    this.cloud_sync.confirm_action = None;
                                    cx.notify();
                                })),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    collapse_id,
                                    SettingsButtonKind::Ghost,
                                    ct("收起"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync.manage_open = false;
                                    cx.notify();
                                })),
                            ),
                    ),
            );
        }
        if confirm_change {
            let cancel_id = "set:conn:cloud:change-cancel";
            let ok_id = "set:conn:cloud:change-confirm";
            rows.push(
                cloud_confirm_card(s)
                    .child(cloud_strong(s, ct("更换连接账号？")))
                    .child(cloud_note(
                        s,
                        ct("断开当前连接后，重新选择连接方式和图库。原库保留，未上传的内容不会转到新账号。"),
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    cancel_id,
                                    SettingsButtonKind::Ghost,
                                    ct("取消"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_cancel_confirm(cx);
                                })),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    ok_id,
                                    SettingsButtonKind::Danger,
                                    ct("断开并更换"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| {
                                        this.cloud_sync_disconnect_from_panel(window, cx);
                                        this.cloud_sync_choose_other_connection(window, cx);
                                    },
                                )),
                            ),
                    ),
            );
        }
        if confirm_disconnect {
            let cancel_id = "set:conn:cloud:disconnect-cancel";
            let ok_id = "set:conn:cloud:disconnect-confirm";
            rows.push(
                cloud_confirm_card(s)
                    .child(cloud_strong(s, ct("断开云同步？")))
                    .child(cloud_note(
                        s,
                        ct("本机和云端内容都会保留。自动同步将停止，系统保存的凭据也会移除。"),
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    cancel_id,
                                    SettingsButtonKind::Ghost,
                                    ct("取消"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_cancel_confirm(cx);
                                })),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    ok_id,
                                    SettingsButtonKind::Danger,
                                    ct("确认断开"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| {
                                        this.cloud_sync_disconnect_from_panel(window, cx);
                                    },
                                )),
                            ),
                    ),
            );
        }

        let (tone_bg, tone_color, tone_icon) = match status.tone {
            CloudStatusTone::Ok => (
                alpha_mul(s.ok_dot, 0.10),
                s.ok_dot,
                IconName::CircleCheck,
            ),
            CloudStatusTone::Busy => (
                alpha_mul(p.accent, 0.10),
                p.accent,
                IconName::RefreshCw,
            ),
            CloudStatusTone::Warn => (
                alpha_mul(s.warn_text, if s.is_dark { 0.18 } else { 0.12 }),
                s.warn_text,
                IconName::TriangleAlert,
            ),
        };
        let mut status_card = h_flex()
            .w_full()
            .min_w(px(0.))
            .items_center()
            .gap(px(10.))
            .p(px(12.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(tone_bg)
            .child(icon_el(tone_icon, 20., tone_color))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tone_color)
                            .child(status.title.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(12.))
                            .line_height(relative(1.45))
                            .text_color(if status.tone == CloudStatusTone::Warn {
                                s.text
                            } else {
                                tone_color
                            })
                            .child(status.desc.clone()),
                    ),
            );
        if let Some(button) = &status.button {
            let label = button.label.clone();
            let kind = button.kind;
            let enabled = button.enabled && !self.cloud_sync.run.pending;
            let action = button.action;
            let id = match action {
                Some(CloudStatusAction::RetryBlocked) => "set:conn:cloud:status-retry-blocked",
                Some(CloudStatusAction::Reconnect) => "set:conn:cloud:status-reconnect",
                Some(CloudStatusAction::RetrySecure) => "set:conn:cloud:status-retry-secure",
                _ => "set:conn:cloud:status-sync",
            };
            let mut btn = self.cloud_hover_button(s, id, kind, label, enabled, cx);
            if let Some(action) = action.filter(|_| enabled) {
                match action {
                    CloudStatusAction::Reconnect => {
                        btn = btn.on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.cloud_sync_begin_reconnect(window, cx);
                            },
                        ));
                    }
                    CloudStatusAction::SyncNow => {
                        btn = btn.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_start_manual(CloudSyncAction::SyncNow, cx);
                        }));
                    }
                    CloudStatusAction::RetryBlocked => {
                        btn = btn.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_start_manual(CloudSyncAction::RetryBlocked, cx);
                        }));
                    }
                    CloudStatusAction::RetrySecure => {
                        btn = btn.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(info) =
                                this.lib.clone().filter(|_| !this.is_fake)
                            {
                                this.cloud_sync_enable_secure_store_now(info, cx);
                            }
                        }));
                    }
                }
            }
            status_card = status_card.child(btn);
        }
        rows.push(status_card);

        let time_text = match (profile.last_success_at, profile.last_attempt_at) {
            (Some(success), Some(attempt)) if success != attempt => ctf(
                "上次成功 · {}　上次尝试 · {}",
                &[
                    ("0", format_cloud_time(success)),
                    ("1", format_cloud_time(attempt)),
                ],
            ),
            (Some(success), _) => {
                ctf("上次成功 · {}", &[("0", format_cloud_time(success))])
            }
            (None, Some(attempt)) => ctf(
                "尚未成功同步　上次尝试 · {}",
                &[("0", format_cloud_time(attempt))],
            ),
            (None, None) => ct("尚未成功同步"),
        };
        let pending_toggle_id = "set:conn:cloud:pending-toggle";
        let time_row = h_flex()
            .w_full()
            .min_w(px(0.))
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.5))
                    .line_height(relative(1.4))
                    .text_color(s.text2)
                    .child(time_text),
            );
        let time_row = if pending_count > 0 || pending_expanded {
            time_row.child(
                self.cloud_hover_button(
                    s,
                    pending_toggle_id,
                    SettingsButtonKind::Ghost,
                    ctf("{0} 条待上传 ›", &[("0", format!("{pending_count}"))]),
                    true,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let expanding = !this.cloud_sync.pending_expanded;
                    this.cloud_sync.pending_expanded = expanding;
                    if expanding
                        && !this.cloud_sync.pending_list_pending
                        && this.cloud_sync.pending_list.entries.is_empty()
                    {
                        this.cloud_sync_request_pending(cx);
                    }
                    cx.notify();
                })),
            )
        } else {
            time_row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .text_color(s.text2)
                    .child(ct("0 条待上传")),
            )
        };
        rows.push(time_row);
        if pending_expanded {
            rows.push(self.cloud_pending_panel(s, cx, &profile, pending_count));
        }
        let outcome: Option<CloudSyncMergeOutcome> = profile
            .last_merge
            .clone()
            .or_else(|| {
                self.cloud_sync
                    .merge_result
                    .as_ref()
                    .map(CloudSyncMergeOutcome::from_result)
            });
        if let Some(outcome) = outcome {
            rows.push(cloud_good(
                s,
                ctf(
                    "本机合并完成，新增 {} 条，跳过 {} 条完全相同的内容。原图库「{}」完整保留。",
                    &[
                        ("0", format!("{}", outcome.imported_items)),
                        ("1", format!("{}", outcome.skipped_identical)),
                        ("2", outcome.source_library_name.clone()),
                    ],
                ),
            ));
        }

        let auto_status = if profile.auto_sync {
            ct("已开启")
        } else {
            ct("已关闭")
        };
        let secure_status = if credential_saving {
            ct("保存中")
        } else if credential_deleting {
            ct("关闭中")
        } else if profile.secure_store {
            ct("已开启")
        } else if profile.last_error == Some(CloudSyncErrorCategory::SecureStoreFailed)
            || credential_error.is_some()
        {
            ct("保存失败")
        } else {
            ct("已关闭")
        };
        let fixed_status = |text: String, s: &SettingsStyle| {
            h_flex()
                .w(px(64.))
                .flex_shrink_0()
                .justify_end()
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .text_color(s.text2)
                        .child(text),
                )
        };
        let auto_row = setting_row_clickable(
            s,
            "set:conn:cloud:auto",
            ct("自动同步"),
            Some(ct("应用运行且电脑唤醒时，每 2 分钟检查当前图库。")),
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(fixed_status(auto_status, s))
                .child(ink_switch(s, profile.auto_sync)),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.cloud_sync_toggle_auto(cx);
        }));
        let secure_enabled = !credential_saving && !credential_deleting;
        let secure_row = setting_row_clickable(
            s,
            "set:conn:cloud:secure-store",
            ct("系统安全保存"),
            Some(ct("允许系统保存凭据，重启后可自动重连。")),
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(fixed_status(secure_status, s))
                .child(ink_switch(s, profile.secure_store))
                .when(!secure_enabled, |d| d.opacity(0.6)),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if this.cloud_sync.credential_saving || this.cloud_sync.credential_deleting {
                return;
            }
            this.cloud_sync_toggle_secure_store(cx);
        }));
        rows.push(cloud_surface(s).child(auto_row).child(cloud_divider(s)).child(secure_row));

        if confirm_disable_secure {
            let cancel_id = "set:conn:cloud:disable-secure-cancel";
            let ok_id = "set:conn:cloud:disable-secure-confirm";
            rows.push(
                cloud_confirm_card(s)
                    .child(cloud_strong(s, ct("关闭系统安全保存？")))
                    .child(cloud_note(
                        s,
                        ct("本次连接和自动同步设置不受影响。将移除保存的凭据，重启后需重新输入。"),
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    cancel_id,
                                    SettingsButtonKind::Ghost,
                                    ct("取消"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_cancel_confirm(cx);
                                })),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    ok_id,
                                    SettingsButtonKind::Danger,
                                    ct("关闭并移除"),
                                    !credential_deleting,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync.confirm_disable_secure = false;
                                    if let Some(info) =
                                        this.lib.clone().filter(|_| !this.is_fake)
                                    {
                                        this.cloud_sync_disable_secure_store_now(info, cx);
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            );
        }
        if profile.last_error == Some(CloudSyncErrorCategory::SecureStoreFailed) {
            rows.push(
                div()
                    .w_full()
                    .text_size(px(12.))
                    .line_height(relative(1.45))
                    .text_color(s.warn_text)
                    .child(ct("未能安全保存。本次同步不受影响，重启需重新输入。请重新开启安全保存。")),
            );
        }
        if let Some(error) = credential_error {
            rows.push(cloud_danger(s, error));
        }
        let summary_text = if restoring {
            ct("正在从系统安全存储恢复凭据…")
        } else if paused {
            let base = if profile.auto_sync {
                ct("已开启 · 已暂停")
            } else {
                ct("自动同步已关闭")
            };
            if needs_auth {
                format!("{base}（需重新授权）")
            } else {
                format!("{base}（需重新输入凭据）")
            }
        } else if profile.auto_sync {
            if profile.secure_store && active {
                ct("自动同步已开启 · 重启后自动重连")
            } else {
                ct("本次自动同步 · 重启后需重新输入凭据")
            }
        } else if profile.secure_store && active {
            ct("手动同步 · 重启后自动重连")
        } else {
            ct("手动同步 · 重启后需重新输入凭据")
        };
        let summary_id = "set:conn:cloud:auto-enable";
        let mut summary = h_flex()
            .w_full()
            .min_h(px(32.))
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.5))
                    .text_color(s.text2)
                    .child(summary_text),
            );
        if !profile.auto_sync && !paused && !restoring {
            summary = summary.child(
                self.cloud_hover_button(
                    s,
                    summary_id,
                    SettingsButtonKind::Ghost,
                    ct("开启自动同步"),
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_toggle_auto(cx);
                })),
            );
        }
        rows.push(summary);
        rows.push(div().pt(px(4.)).child(self.cloud_scope_block(s, cx)));
        rows.push(div().pt(px(4.)).child(self.cloud_conflicts_block(s, window, cx)));
        v_flex()
            .w_full()
            .min_w(px(0.))
            .gap(px(10.))
            .pt(px(2.))
            .children(rows)
    }
}
