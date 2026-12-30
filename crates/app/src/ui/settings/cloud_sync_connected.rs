//! 设置 → 云同步：已连接状态、安全保存、自动同步、断开确认与冲突原稿面板。

use fullfold_core::{CloudSyncAction, CloudSyncConflictKind};
use gpui_kit::component::input::{Textarea, TextareaState};

use super::cloud_sync::{cloud_progress_text, cloud_remote_location};
use super::rows::*;
use super::*;
use crate::Job;
use crate::state::cloud_credentials::is_body_conflict_path;

impl AppView {
    fn ensure_cloud_conflict_body_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        text: &str,
    ) -> Entity<TextareaState> {
        if let Some(input) = self.cloud_sync.conflict_body.input.clone() {
            if input.read(cx).value() != text {
                input.update(cx, |state, cx| state.set_value(text, window, cx));
            }
            return input;
        }
        let text = text.to_string();
        let w = &mut *window;
        let input = cx.new(move |cx| {
            let mut state = TextareaState::new(w, cx);
            state.set_value(text, w, cx);
            state
        });
        self.cloud_sync.conflict_body.input = Some(input.clone());
        input
    }

    pub(super) fn cloud_conflicts_block(
        &mut self,
        s: &SettingsStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let conflicts = self.cloud_sync.conflicts.clone();
        let pending = self.cloud_sync.conflicts_pending;
        let error = self.cloud_sync.conflicts_error.clone();
        let resolve_pending = self.cloud_sync.resolve_pending.clone();
        let body_loading = self.cloud_sync.conflict_body.loading_id.clone();
        let body_loaded = self.cloud_sync.conflict_body.loaded_id.clone();
        let body_error = self.cloud_sync.conflict_body.error.clone();
        let body_text = self.cloud_sync.conflict_body.text.clone();
        let refresh_id = "set:conn:cloud:conflicts-refresh";
        let mut block = v_flex().w_full().gap(px(5.)).child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.text_strong)
                        .child(crate::i18n::t("冲突原稿")),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        refresh_id,
                        SettingsButtonKind::Ghost,
                        crate::i18n::t("刷新").to_string(),
                        !pending,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_request_conflicts(cx);
                    })),
                ),
        );
        if pending {
            block = block.child(muted_note(s, crate::i18n::t("正在读取冲突原稿…")));
            return block;
        }
        if let Some(error) = error {
            block = block.child(
                div()
                    .text_size(px(11.5))
                    .text_color(self.palette.danger)
                    .child(error),
            );
            return block;
        }
        if conflicts.is_empty() {
            block = block.child(muted_note(s, crate::i18n::t("没有待处理的冲突原稿")));
            return block;
        }
        for (conflict_index, conflict) in conflicts.into_iter().enumerate() {
            let item_id = conflict.item_id.clone();
            let mut card = v_flex()
                .w_full()
                .rounded(px(CONTROL_RADIUS))
                .bg(s.control_bg)
                .p(px(9.))
                .gap(px(4.));
            match conflict.kind {
                CloudSyncConflictKind::Title => {
                    card = card.child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text_strong)
                            .child(crate::i18n::tf(
                                "标题冲突：{}",
                                &[("0", conflict.item_title.clone())],
                            )),
                    );
                    if let Some(current) = conflict.current_title.clone() {
                        card = card.child(
                            div()
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(crate::i18n::tf("当前展示：{}", &[("0", current)])),
                        );
                    }
                    for (index, original) in conflict.original_titles.iter().enumerate() {
                        let original = original.clone();
                        let item_id = item_id.clone();
                        let id = format!(
                            "set:conn:cloud:use-title-{}-{conflict_index}-{index}",
                            conflict.id
                        );
                        let hover = self.hover_value(&id);
                        let hover_id = id.clone();
                        let row = h_flex()
                            .w_full()
                            .min_w(px(0.))
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .text_size(px(11.5))
                                    .text_color(s.text2)
                                    .child(crate::i18n::tf(
                                        "原稿 {}：{}",
                                        &[("0", format!("{}", index + 1)), ("1", original.clone())],
                                    )),
                            )
                            .child(
                                small_button(s, &id, crate::i18n::t("采用此原稿"), hover)
                                    .when(resolve_pending.is_some(), |d| d.opacity(0.55))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        this.set_hover_target(
                                            &hover_id,
                                            if *hovered { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if this.cloud_sync.resolve_pending.is_none() {
                                            this.cloud_sync_resolve_title(&item_id, &original, cx);
                                        }
                                    })),
                            );
                        card = card.child(row);
                    }
                    card = card.child(muted_note(
                        s,
                        crate::i18n::t("采用后会作为新的本地标题变更，在下次同步上传并清除冲突。"),
                    ));
                }
                CloudSyncConflictKind::Attachment => {
                    let relative = conflict.relative_path.clone().unwrap_or_default();
                    let is_body = is_body_conflict_path(&relative);
                    let heading = if is_body {
                        crate::i18n::tf("正文冲突副本：{}", &[("0", relative.clone())])
                    } else {
                        crate::i18n::tf("附件冲突副本：{}", &[("0", relative.clone())])
                    };
                    card = card.child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text_strong)
                            .child(heading),
                    );
                    card = card.child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .text_color(s.text2)
                            .child(crate::i18n::tf(
                                "{} · {} · {} 字节",
                                &[
                                    ("0", conflict.item_title.clone()),
                                    ("1", relative.clone()),
                                    ("2", format!("{}", conflict.bytes)),
                                ],
                            )),
                    );
                    if let Some(path) = conflict.file_path.clone() {
                        card = card.child(
                            div()
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(crate::i18n::tf(
                                    "所在位置：{}",
                                    &[("0", path.display().to_string())],
                                )),
                        );
                        let mut buttons = h_flex().w_full().flex_wrap().gap(px(8.));
                        if is_body {
                            let view_id = format!("set:conn:cloud:conflict-body-{conflict_index}");
                            let hover = self.hover_value(&view_id);
                            let hover_id = view_id.clone();
                            let conflict_id = conflict.id.clone();
                            let path_for_view = path.clone();
                            let loading = body_loading.as_deref() == Some(conflict.id.as_str());
                            let label = if loading {
                                crate::i18n::t("正在读取正文原稿…").to_string()
                            } else {
                                crate::i18n::t("查看正文原稿").to_string()
                            };
                            buttons = buttons.child(
                                small_button(s, &view_id, label, hover)
                                    .when(loading, |d| d.opacity(0.55))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        this.set_hover_target(
                                            &hover_id,
                                            if *hovered { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.cloud_sync_request_conflict_body(
                                            &conflict_id,
                                            &path_for_view,
                                            cx,
                                        );
                                    })),
                            );
                        }
                        let reveal_id = format!("set:conn:cloud:conflict-reveal-{conflict_index}");
                        let hover = self.hover_value(&reveal_id);
                        let hover_id = reveal_id.clone();
                        let path_reveal = path.clone();
                        buttons = buttons.child(
                            ghost_button(s, &reveal_id, crate::i18n::t("在文件夹中显示"), hover)
                                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                    this.set_hover_target(
                                        &hover_id,
                                        if *hovered { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.bg.send(Job::RevealPath {
                                        path: path_reveal.clone(),
                                    });
                                    cx.notify();
                                })),
                        );
                        card = card.child(buttons);
                    }
                    if is_body {
                        if let Some(error) = body_error.clone() {
                            card = card.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(self.palette.danger)
                                    .child(error),
                            );
                        }
                        if body_loaded.as_deref() == Some(conflict.id.as_str())
                            && let Some(text) = body_text.clone()
                        {
                            let input = self.ensure_cloud_conflict_body_input(window, cx, &text);
                            card = card.child(
                                v_flex()
                                    .id(format!(
                                        "set:conn:cloud:conflict-body-view-{conflict_index}"
                                    ))
                                    .w_full()
                                    .rounded(px(CONTROL_RADIUS))
                                    .bg(s.group_bg)
                                    .p(px(8.))
                                    .child(
                                        Textarea::new(&input)
                                            .appearance(false)
                                            .bordered(false)
                                            .readonly(true)
                                            .h(px(180.))
                                            .w_full()
                                            .text_size(px(11.5))
                                            .text_color(s.text),
                                    ),
                            );
                        }
                        card = card.child(muted_note(
                            s,
                            crate::i18n::t(
                                "正文原稿只在应用内以只读方式显示并保留原文，不会自动用系统程序打开；可在文件夹中定位后手动整理。",
                            ),
                        ));
                    } else {
                        card = card.child(muted_note(
                            s,
                            crate::i18n::t(
                                "两份原稿均已保留，不会自动覆盖，也不会自动用系统程序打开云端附件；可在文件夹中定位后手动整理。",
                            ),
                        ));
                    }
                }
            }
            block = block.child(card);
        }
        block
    }

    fn cloud_last_success_lines(
        &self,
        profile: &crate::state::cloud_sync::CloudSyncPrefs,
    ) -> Vec<String> {
        let Some(ms) = profile.last_success_at else {
            return vec![crate::i18n::t("尚未成功同步").to_string()];
        };
        let time = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
            .map(|dt| {
                dt.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| ms.to_string());
        vec![
            time,
            crate::i18n::tf(
                "上传 {} 批 / 拉取 {} 批 · 新增 {} · 更新 {} · 冲突 {}",
                &[
                    ("0", format!("{}", profile.pushed_batches)),
                    ("1", format!("{}", profile.pulled_batches)),
                    ("2", format!("{}", profile.items_created)),
                    ("3", format!("{}", profile.items_updated)),
                    ("4", format!("{}", profile.conflicts)),
                ],
            ),
        ]
    }

    pub(super) fn cloud_connected_rows(
        &mut self,
        s: &SettingsStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let profile = self.cloud_sync.profile.clone().expect("已连接应有配置");
        let location = cloud_remote_location(
            profile.provider,
            &profile.endpoint,
            &profile.bucket,
            &profile.region,
            &profile.prefix,
        );
        let status = self.cloud_sync.status.clone();
        let mut rows = Vec::new();
        let status_label = if status.enabled {
            crate::i18n::t("已启用同步")
        } else {
            crate::i18n::t("尚未启用同步")
        };
        rows.push(
            setting_row_custom(
                s,
                row_info_lines(s, crate::i18n::t("云同步连接"), [location]),
                status_dot_label(s, status_label, status.enabled),
            )
            .py(px(7.)),
        );
        rows.push(div().w_full().py(px(7.)).child(row_info_lines(
            s,
            crate::i18n::t("上次成功"),
            self.cloud_last_success_lines(&profile),
        )));
        let mut pending_text = if status.pending_changes > 0 {
            crate::i18n::tf(
                "待处理 {} 项（其中被隔离 {} 项）",
                &[
                    ("0", format!("{}", status.pending_changes)),
                    ("1", format!("{}", status.blocked_changes)),
                ],
            )
        } else {
            crate::i18n::t("没有待处理变更").to_string()
        };
        if let Some(seq) = status.inflight_seq {
            pending_text.push_str(&crate::i18n::tf(
                " · 进行中批次 {}",
                &[("0", format!("{seq}"))],
            ));
        }
        let mut status_lines = vec![pending_text];
        if let Some(progress) = &self.cloud_sync.run.progress {
            status_lines.push(cloud_progress_text(progress));
        }
        if self.cloud_sync.run.remaining_batches > 0
            || self.cloud_sync.run.remaining_recovery > 0
        {
            status_lines.push(
                crate::i18n::tf(
                    "分批收取已暂停：还有 {} 批云端变更、{} 项清空恢复；点「立即同步」或等下一次自动检查继续。",
                    &[
                        ("0", format!("{}", self.cloud_sync.run.remaining_batches)),
                        ("1", format!("{}", self.cloud_sync.run.remaining_recovery)),
                    ],
                )
                .to_string(),
            );
        }
        if let Some(retry) = &self.cloud_sync.run.retry {
            status_lines.push(crate::i18n::tf(
                "连接失败，将在约 {} 秒后进行第 {} / {} 次自动重试",
                &[
                    ("0", format!("{}", (retry.delay_ms + 999) / 1000)),
                    ("1", format!("{}", retry.attempt)),
                    ("2", format!("{}", retry.max_attempts)),
                ],
            ));
        }
        if let Some(error) = &self.cloud_sync.run.error {
            status_lines.push(error.clone());
        }
        rows.push(div().w_full().py(px(7.)).child(row_info_lines(
            s,
            crate::i18n::t("进度与待处理"),
            status_lines,
        )));

        let secure_on = profile.secure_store;
        let saving = self.cloud_sync.credential_saving;
        let secure_desc = if saving {
            crate::i18n::t("正在保存到系统安全存储…").to_string()
        } else if secure_on {
            crate::i18n::t(
                "已允许：凭据保存在本机系统安全存储（按 Fullfold 版别、图库、本机实例与规范化服务目标隔离），用于重启后自动连接；不会写入磁盘配置、图库或日志。关闭将删除本机该凭据并停止自动同步。",
            )
            .to_string()
        } else if let Some(error) = self.cloud_sync.credential_error.clone() {
            error
        } else {
            crate::i18n::t(
                "凭据不会自动保存。允许后将写入本机系统安全存储，用于重启后自动连接；不会写入磁盘配置、图库或日志。",
            )
            .to_string()
        };
        rows.push(
            div().child(
                setting_row_clickable(
                    s,
                    "set:conn:cloud:secure-store",
                    crate::i18n::t("系统安全保存"),
                    Some(secure_desc),
                    ink_switch(s, secure_on),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_toggle_secure_store(cx);
                })),
            ),
        );
        let auto_on = profile.auto_sync && profile.secure_store;
        let auto_desc = if !profile.secure_store {
            crate::i18n::t(
                "需先允许系统安全保存凭据。开启后合并本机改动，启动或切回时检查，运行期间每两分钟轻查云端；断线有界重试。",
            )
            .to_string()
        } else if saving {
            crate::i18n::t("请等待系统安全保存完成后，再开启自动同步。").to_string()
        } else {
            crate::i18n::t(
                "开启后合并本机改动，启动或切回时检查，运行期间每两分钟轻查云端；断线有界重试。",
            )
            .to_string()
        };
        rows.push(
            div().child(
                setting_row_clickable(
                    s,
                    "set:conn:cloud:auto",
                    crate::i18n::t("自动同步"),
                    Some(auto_desc),
                    ink_switch(s, auto_on),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_toggle_auto(cx);
                })),
            ),
        );
        let busy = self.cloud_sync.run.pending || self.cloud_sync.test.pending;
        let blocked = status.blocked_changes > 0;
        let mut actions = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .py(px(7.));
        actions = actions.child(
            self.cloud_hover_button(
                s,
                "set:conn:cloud:sync-now",
                SettingsButtonKind::Primary,
                if busy {
                    crate::i18n::t("同步中…").to_string()
                } else {
                    crate::i18n::t("立即同步").to_string()
                },
                !busy,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync_start_manual(CloudSyncAction::SyncNow, cx);
            })),
        );
        if blocked {
            actions = actions.child(
                self.cloud_hover_button(
                    s,
                    "set:conn:cloud:retry-blocked",
                    SettingsButtonKind::Secondary,
                    crate::i18n::t("重试失败项").to_string(),
                    !busy,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_start_manual(CloudSyncAction::RetryBlocked, cx);
                })),
            );
        }
        if self.cloud_sync.run.error.is_some() && !busy {
            actions = actions.child(
                self.cloud_hover_button(
                    s,
                    "set:conn:cloud:retry-error",
                    SettingsButtonKind::Secondary,
                    crate::i18n::t("重试").to_string(),
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let action = if this.cloud_sync.status.blocked_changes > 0 {
                        CloudSyncAction::RetryBlocked
                    } else {
                        CloudSyncAction::SyncNow
                    };
                    this.cloud_sync_start_manual(action, cx);
                })),
            );
        }
        actions = actions.child(
            self.cloud_hover_button(
                s,
                "set:conn:cloud:disconnect",
                SettingsButtonKind::Ghost,
                crate::i18n::t("断开连接").to_string(),
                true,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync.confirm_disconnect = true;
                this.cloud_sync.confirm_action = None;
                cx.notify();
            })),
        );
        rows.push(div().child(actions));
        if self.cloud_sync.confirm_disconnect {
            let cancel_id = "set:conn:cloud:disconnect-cancel";
            let ok_id = "set:conn:cloud:disconnect-ok";
            rows.push(
                v_flex()
                    .w_full()
                    .rounded(px(CONTROL_RADIUS))
                    .bg(s.control_bg)
                    .p(px(10.))
                    .gap(px(5.))
                    .child(muted_note(
                        s,
                        crate::i18n::t(
                            "断开后将移除本机连接配置、本次会话凭据，并删除系统安全存储中本图库对应的凭据；不删除本地图库、条目或同步状态，也不会删除云端内容。需要同步时可重新输入凭据连接。",
                        ),
                    ))
                    .child(
                        h_flex().justify_end().gap(px(8.)).child(
                            self.cloud_hover_button(
                                s,
                                cancel_id,
                                SettingsButtonKind::Ghost,
                                crate::i18n::t("取消").to_string(),
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.cloud_sync_cancel_confirm(cx);
                            })),
                        ).child(
                            self.cloud_hover_button(
                                s,
                                ok_id,
                                SettingsButtonKind::Danger,
                                crate::i18n::t("确认断开").to_string(),
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.cloud_sync_disconnect(window, cx);
                            })),
                        ),
                    ),
            );
        }
        rows.push(
            div()
                .w_full()
                .py(px(4.))
                .child(self.cloud_conflicts_block(s, window, cx)),
        );
        rows
    }
}
