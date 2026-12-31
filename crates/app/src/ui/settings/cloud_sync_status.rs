//! 设置 → 云同步：已连接 Dashboard 的状态机与待上传清单展开面板。

use fullfold_core::{CloudSyncPendingKind, CloudSyncPendingState};
use crate::state::cloud_sync::{CloudSyncErrorCategory, CloudSyncPrefs};

use super::cloud_sync::*;
use super::rows::*;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CloudStatusTone {
    Ok,
    Busy,
    Warn,
}

#[derive(Clone, Copy)]
pub(super) enum CloudStatusAction {
    SyncNow,
    RetryBlocked,
    Reconnect,
    RetrySecure,
}

pub(super) struct CloudStatusButton {
    pub(super) label: String,
    pub(super) kind: SettingsButtonKind,
    pub(super) enabled: bool,
    pub(super) action: Option<CloudStatusAction>,
}

pub(super) struct CloudStatusView {
    pub(super) tone: CloudStatusTone,
    pub(super) title: String,
    pub(super) desc: String,
    pub(super) button: Option<CloudStatusButton>,
}

/// 状态卡路由优先级：恢复中 → 授权失效 → 无活动凭据（一律重启需凭据）→ 已连接状态机。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloudStatusRoute {
    Restoring,
    NeedsAuth,
    RestartNeedsCreds,
    Active,
}

pub(crate) fn cloud_status_route(
    restoring: bool,
    active: bool,
    last_error: Option<CloudSyncErrorCategory>,
) -> CloudStatusRoute {
    if restoring {
        CloudStatusRoute::Restoring
    } else if last_error == Some(CloudSyncErrorCategory::NeedsAuth) {
        CloudStatusRoute::NeedsAuth
    } else if !active {
        CloudStatusRoute::RestartNeedsCreds
    } else {
        CloudStatusRoute::Active
    }
}

fn pending_kind_label(kind: CloudSyncPendingKind) -> String {
    match kind {
        CloudSyncPendingKind::Article => ct("网页"),
        CloudSyncPendingKind::Image => ct("图片"),
        CloudSyncPendingKind::Video => ct("视频"),
        CloudSyncPendingKind::Library => ct("图库配置"),
        CloudSyncPendingKind::Purge => ct("清空操作"),
        CloudSyncPendingKind::Unknown => ct("未知条目"),
    }
}

fn pending_wait_reason(
    profile: &CloudSyncPrefs,
    active: bool,
) -> String {
    match profile.last_error {
        Some(CloudSyncErrorCategory::Offline) => ct("等待联网"),
        Some(CloudSyncErrorCategory::NeedsAuth) => ct("等待重新授权"),
        Some(CloudSyncErrorCategory::RestartNeedsCreds) => ct("等待重新输入凭据"),
        Some(CloudSyncErrorCategory::RateLimited) => ct("等待限流结束"),
        Some(CloudSyncErrorCategory::SpaceFull) => ct("等待云服务释放空间"),
        Some(CloudSyncErrorCategory::PermissionDenied) => ct("等待开放读写权限"),
        Some(CloudSyncErrorCategory::Blocked) => ct("等待上传"),
        _ => {
            if profile.auto_sync && active {
                ct("等待上传")
            } else {
                ct("等待手动同步")
            }
        }
    }
}

fn restart_needs_creds_status(
    profile: &CloudSyncPrefs,
    detail: Option<String>,
) -> CloudStatusView {
    let base = if profile.auto_sync {
        ct("重启后需要重新输入凭据，已暂停联网。原自动同步意愿已保留，重新输入凭据并测试后会恢复并触发一次同步。本机内容与上次同步记录仍保留。")
    } else {
        ct("重启后需要重新输入凭据，已暂停联网。原自动同步意愿为关闭，重新输入凭据后仍为手动同步。本机内容与上次同步记录仍保留。")
    };
    let desc = match detail {
        Some(detail) if !detail.trim().is_empty() => format!("{base}\n{detail}"),
        _ => base,
    };
    CloudStatusView {
        tone: CloudStatusTone::Warn,
        title: ct("重启后需要凭据"),
        desc,
        button: Some(CloudStatusButton {
            label: ct("重新填写凭据"),
            kind: SettingsButtonKind::Primary,
            enabled: true,
            action: Some(CloudStatusAction::Reconnect),
        }),
    }
}

fn needs_auth_status(profile: &CloudSyncPrefs, credential_notice: Option<String>) -> CloudStatusView {
    let desc = credential_notice.unwrap_or_else(|| {
        if profile.auto_sync {
            ct("自动同步已暂停，请重新填写凭据；连接成功后会恢复自动同步并触发一次同步。")
        } else {
            ct("请重新填写凭据后再同步。")
        }
    });
    CloudStatusView {
        tone: CloudStatusTone::Warn,
        title: ct("授权已失效"),
        desc,
        button: Some(CloudStatusButton {
            label: ct("重新填写凭据"),
            kind: SettingsButtonKind::Primary,
            enabled: true,
            action: Some(CloudStatusAction::Reconnect),
        }),
    }
}

fn blocked_status(blocked: usize, busy: bool) -> CloudStatusView {
    let desc = if blocked > 0 {
        ctf(
            "有 {} 条超过服务限制，原件已保留。请检查待上传清单后重试失败项。",
            &[("0", format!("{blocked}"))],
        )
    } else {
        ct("文件超过服务限制，原件已保留。请检查待上传清单。")
    };
    CloudStatusView {
        tone: CloudStatusTone::Warn,
        title: ct("条目超限"),
        desc,
        button: Some(CloudStatusButton {
            label: ct("重试失败项"),
            kind: SettingsButtonKind::Primary,
            enabled: !busy,
            action: Some(CloudStatusAction::RetryBlocked),
        }),
    }
}

impl AppView {
    pub(super) fn cloud_dashboard_status(&self, profile: &CloudSyncPrefs, now_ms: i64) -> CloudStatusView {
        let active = self.cloud_sync.active_target.is_some();
        match cloud_status_route(
            self.cloud_sync.credential_restoring,
            active,
            profile.last_error,
        ) {
            CloudStatusRoute::Restoring => {
                return CloudStatusView {
                    tone: CloudStatusTone::Busy,
                    title: ct("正在恢复凭据"),
                    desc: ct("正在从系统安全存储读取本图库凭据…"),
                    button: None,
                };
            }
            CloudStatusRoute::NeedsAuth => {
                return needs_auth_status(profile, self.cloud_sync.credential_notice.clone());
            }
            CloudStatusRoute::RestartNeedsCreds => {
                let detail = if profile.last_error
                    == Some(CloudSyncErrorCategory::SecureStoreFailed)
                {
                    self.cloud_sync
                        .credential_notice
                        .clone()
                        .or_else(|| profile.last_error_message.clone())
                } else {
                    profile.last_error_message.clone()
                };
                return restart_needs_creds_status(profile, detail);
            }
            CloudStatusRoute::Active => {}
        }
        let blocked_changes = self.cloud_sync.status.blocked_changes;
        if blocked_changes > 0 || profile.last_error == Some(CloudSyncErrorCategory::Blocked) {
            return blocked_status(blocked_changes, self.cloud_sync.run.pending);
        }
        if self.cloud_sync.run.pending {
            let desc = self
                .cloud_sync
                .run
                .progress
                .as_ref()
                .map(cloud_progress_text)
                .unwrap_or_else(|| ct("正在收发图库更新…"));
            return CloudStatusView {
                tone: CloudStatusTone::Busy,
                title: ct("正在同步"),
                desc,
                button: None,
            };
        }
        if let Some(category) = profile.last_error {
            match category {
                CloudSyncErrorCategory::NeedsAuth => {
                    return needs_auth_status(profile, self.cloud_sync.credential_notice.clone());
                }
                CloudSyncErrorCategory::SecureStoreFailed => {
                    let saving = self.cloud_sync.credential_saving;
                    return CloudStatusView {
                        tone: CloudStatusTone::Warn,
                        title: ct("系统安全保存失败"),
                        desc: ct("仅安全保存失败，本次连接仍可同步；重启后需要重新输入凭据。请重新开启安全保存。"),
                        button: Some(CloudStatusButton {
                            label: if saving { ct("保存中…") } else { ct("重试保存") },
                            kind: SettingsButtonKind::Primary,
                            enabled: !saving,
                            action: Some(CloudStatusAction::RetrySecure),
                        }),
                    };
                }
                CloudSyncErrorCategory::RestartNeedsCreds => {
                    return restart_needs_creds_status(profile, None);
                }
                CloudSyncErrorCategory::SpaceFull => {
                    return CloudStatusView {
                        tone: CloudStatusTone::Warn,
                        title: ct("云端空间不足"),
                        desc: ct("请在云服务中释放空间，再继续上传。本机改动已保留。"),
                        button: Some(CloudStatusButton {
                            label: ct("释放空间后重试"),
                            kind: SettingsButtonKind::Primary,
                            enabled: true,
                            action: Some(CloudStatusAction::SyncNow),
                        }),
                    };
                }
                CloudSyncErrorCategory::PermissionDenied => {
                    return CloudStatusView {
                        tone: CloudStatusTone::Warn,
                        title: ct("没有写入权限"),
                        desc: ct("请为同步目录开放读写权限，再重新检查。"),
                        button: Some(CloudStatusButton {
                            label: ct("重新检查权限"),
                            kind: SettingsButtonKind::Primary,
                            enabled: true,
                            action: Some(CloudStatusAction::SyncNow),
                        }),
                    };
                }
                CloudSyncErrorCategory::Offline => {
                    let tail = if profile.auto_sync && active {
                        ct("自动同步已开启，联网后会续传。")
                    } else {
                        ct("联网后请手动重试。")
                    };
                    return CloudStatusView {
                        tone: CloudStatusTone::Warn,
                        title: ct("当前离线"),
                        desc: format!("{}{}", ct("本机改动已保留。"), tail),
                        button: Some(CloudStatusButton {
                            label: ct("已联网，重试"),
                            kind: SettingsButtonKind::Primary,
                            enabled: true,
                            action: Some(CloudStatusAction::SyncNow),
                        }),
                    };
                }
                CloudSyncErrorCategory::RateLimited => {
                    let remaining_ms = profile
                        .retry_after_until_ms
                        .map(|until| until.saturating_sub(now_ms))
                        .unwrap_or(0);
                    let secs = ((remaining_ms + 999) / 1000).max(0);
                    if secs > 0 {
                        return CloudStatusView {
                            tone: CloudStatusTone::Warn,
                            title: ct("请求过于频繁"),
                            desc: ctf(
                                "云服务要求稍后再试。本机改动已保留，请等待约 {} 秒后再检查。",
                                &[("0", format!("{secs}"))],
                            ),
                            button: Some(CloudStatusButton {
                                label: ctf("等待 {} 秒", &[("0", format!("{secs}"))]),
                                kind: SettingsButtonKind::Secondary,
                                enabled: false,
                                action: None,
                            }),
                        };
                    }
                    return CloudStatusView {
                        tone: CloudStatusTone::Warn,
                        title: ct("请求过于频繁"),
                        desc: ct("等待时间已过，可以继续同步。"),
                        button: Some(CloudStatusButton {
                            label: ct("继续同步"),
                            kind: SettingsButtonKind::Primary,
                            enabled: true,
                            action: Some(CloudStatusAction::SyncNow),
                        }),
                    };
                }
                CloudSyncErrorCategory::Blocked => {
                    return blocked_status(
                        self.cloud_sync.status.blocked_changes,
                        self.cloud_sync.run.pending,
                    );
                }
                CloudSyncErrorCategory::CreateInterrupted => {
                    return CloudStatusView {
                        tone: CloudStatusTone::Warn,
                        title: ct("创建云端图库中断"),
                        desc: ct("网络中断，云端可能留有空目录。重试会复用空目录，不重复创建、不覆盖，也不会自动删除。"),
                        button: Some(CloudStatusButton {
                            label: ct("重试"),
                            kind: SettingsButtonKind::Primary,
                            enabled: true,
                            action: Some(CloudStatusAction::SyncNow),
                        }),
                    };
                }
                CloudSyncErrorCategory::Unknown => {
                    let desc = profile
                        .last_error_message
                        .clone()
                        .or_else(|| self.cloud_sync.run.error.clone())
                        .unwrap_or_else(|| ct("云服务没有响应，未上传的内容仍在本机。"));
                    return CloudStatusView {
                        tone: CloudStatusTone::Warn,
                        title: ct("同步失败"),
                        desc,
                        button: Some(CloudStatusButton {
                            label: ct("重试"),
                            kind: SettingsButtonKind::Primary,
                            enabled: true,
                            action: Some(CloudStatusAction::SyncNow),
                        }),
                    };
                }
            }
        }
        if let Some(error) = self.cloud_sync.run.error.clone() {
            return CloudStatusView {
                tone: CloudStatusTone::Warn,
                title: ct("同步失败"),
                desc: error,
                button: Some(CloudStatusButton {
                    label: ct("重试"),
                    kind: SettingsButtonKind::Primary,
                    enabled: true,
                    action: Some(CloudStatusAction::SyncNow),
                }),
            };
        }
        let pending = self.cloud_sync.status.pending_changes;
        if pending > 0 {
            let desc = if profile.auto_sync && active {
                ct("已排队，稍后自动上传。")
            } else {
                ct("自动同步已关闭，请手动上传。")
            };
            return CloudStatusView {
                tone: CloudStatusTone::Busy,
                title: ctf("有 {} 条待上传", &[("0", format!("{pending}"))]),
                desc,
                button: Some(CloudStatusButton {
                    label: ct("立即同步"),
                    kind: SettingsButtonKind::Secondary,
                    enabled: true,
                    action: Some(CloudStatusAction::SyncNow),
                }),
            };
        }
        CloudStatusView {
            tone: CloudStatusTone::Ok,
            title: ct("已同步"),
            desc: if profile.last_success_at.is_some() {
                ct("本机已收齐云端更新。")
            } else {
                ct("当前图库没有待上传的内容。")
            },
            button: Some(CloudStatusButton {
                label: ct("立即同步"),
                kind: SettingsButtonKind::Secondary,
                enabled: true,
                action: Some(CloudStatusAction::SyncNow),
            }),
        }
    }

    pub(super) fn cloud_pending_panel(&mut self, s: &SettingsStyle, cx: &mut Context<Self>, profile: &CloudSyncPrefs, pending_count: usize) -> Div {
        let active = self.cloud_sync.active_target.is_some();
        let pending_flag = self.cloud_sync.pending_list_pending;
        let error = self.cloud_sync.pending_list_error.clone();
        let mut entries = self.cloud_sync.pending_list.entries.clone();
        entries.sort_by_key(|item| {
            if item.state == CloudSyncPendingState::Blocked {
                0
            } else {
                1
            }
        });
        let total = self.cloud_sync.pending_list.total.max(pending_count);
        let refresh_id = "set:conn:cloud:pending-refresh";
        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(cloud_strong(
                s,
                ctf("待上传 · {} 条", &[("0", format!("{total}"))]),
            ))
            .child(
                self.cloud_hover_button(
                    s,
                    refresh_id,
                    SettingsButtonKind::Ghost,
                    ct("刷新"),
                    !pending_flag,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_request_pending(cx);
                })),
            );
        let mut body = v_flex()
            .w_full()
            .min_w(px(0.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(s.control_bg)
            .px(px(12.))
            .py(px(6.))
            .gap(px(2.))
            .child(header);
        if pending_flag && entries.is_empty() {
            body = body.child(cloud_note(s, ct("正在读取待上传清单…")));
            return body;
        }
        if let Some(error) = error {
            body = body
                .child(cloud_danger(s, error))
                .child(cloud_note(s, ct("可点击刷新重试。")));
            return body;
        }
        if entries.is_empty() {
            body = body.child(cloud_note(
                s,
                if total == 0 {
                    ct("当前没有待上传的内容。")
                } else {
                    ct("待上传清单暂未返回条目，可点击刷新重试。")
                },
            ));
            return body;
        }
        let shown = entries.len().min(5);
        let mut list = v_flex()
            .id("set:conn:cloud:pending-scroll")
            .w_full()
            .min_w(px(0.))
            .max_h(px(200.))
            .overflow_y_scrollbar();
        for (index, item) in entries.iter().take(shown).enumerate() {
            if index > 0 {
                list = list.child(cloud_divider(s));
            }
            let blocked = item.state == CloudSyncPendingState::Blocked;
            let reason = if blocked {
                item.reason
                    .clone()
                    .unwrap_or_else(|| ct("超过服务限制，原件保留在本机"))
            } else {
                pending_wait_reason(profile, active)
            };
            list = list.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(6.))
                    .py(px(3.))
                    .child(icon_el(
                        if blocked {
                            IconName::TriangleAlert
                        } else {
                            IconName::Folder
                        },
                        13.,
                        if blocked { s.warn_text } else { s.text2 },
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(0.))
                            .child(
                                div()
                                    .w_full()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .line_height(relative(1.3))
                                    .text_size(px(11.5))
                                    .text_color(s.text_strong)
                                    .child(item.title.clone()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .line_height(relative(1.3))
                                    .text_size(px(11.))
                                    .text_color(if blocked { s.warn_text } else { s.text2 })
                                    .child(format!(
                                        "{} · {}",
                                        pending_kind_label(item.kind),
                                        reason
                                    )),
                            ),
                    ),
            );
        }
        body = body.child(list);
        if total > shown {
            body = body
                .child(cloud_divider(s))
                .child(cloud_note(
                    s,
                    ctf("另有 {} 条未显示。", &[("0", format!("{}", total - shown))]),
                ));
        }
        body
    }
}
