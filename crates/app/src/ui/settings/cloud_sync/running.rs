//! 云同步运行态：当前存储、我的图库（自动同步/状态/同步视频）、最近同步记录与版本历史入口。

use super::*;
use super::widgets::*;

impl AppView {
    /// 运行态页面（scene Running / DevicesPairing 的底层背景）。
    pub(super) fn render_cloud_running(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(connection) = self.cloud_sync.connection.clone() else {
            return self.render_cloud_start(s, cx);
        };
        let kind = connection.kind();
        let provider = cloud_provider_name(kind);
        let address = connection.address_summary();
        let enabled = self.cloud_sync.enabled;
        let paused = self.cloud_sync.paused;
        let status = self.cloud_sync.status.clone();
        let now_ms = cloud_now_ms();
        let progress_line: Option<String> = self
            .cloud_sync
            .progress
            .as_ref()
            .map(sync_progress_line);
        let skipped_count = self.cloud_sync.skipped_oversize.len();
        let status_line = if let Some(line) = progress_line {
            line
        } else if status == CloudSyncStatus::PartialUpload && skipped_count > 0 {
            oversize_notice(skipped_count)
        } else {
            daily_status_line(&status, enabled, paused, Some(kind))
        };
        let warn = enabled
            && !paused
            && matches!(
                &status,
                CloudSyncStatus::QuotaFull
                    | CloudSyncStatus::Conflict
                    | CloudSyncStatus::AuthExpired
                    | CloudSyncStatus::Error(_)
                    | CloudSyncStatus::PartialUpload
            );
        let actions = daily_actions(&status, enabled, paused);
        let quota_blocked = enabled && !paused && status == CloudSyncStatus::QuotaFull;

        // ---- 当前存储 ----
        let storage_info = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(provider),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.4))
                    .text_color(s.text2)
                    .child(address),
            );
        let mut storage_controls: Vec<Stateful<Div>> = Vec::new();
        if kind == crate::state::cloud_sync::CloudBackendKind::SelfHosted {
            let key = "set:cloud:devices";
            storage_controls.push(cloud_button(
                s,
                key,
                "设备与配对码",
                SettingsButtonKind::Secondary,
                true,
                self.hover_value(key),
                |this, _, _, cx| this.cloud_sync_open_devices(cx),
                cx,
            ));
        }
        let change_key = "set:cloud:change";
        storage_controls.push(cloud_button(
            s,
            change_key,
            "更换存储",
            SettingsButtonKind::Secondary,
            true,
            self.hover_value(change_key),
            |this, _, _, cx| this.cloud_sync_change_storage(cx),
            cx,
        ));
        let disconnect_key = "set:cloud:disconnect";
        storage_controls.push(cloud_button(
            s,
            disconnect_key,
            "断开",
            SettingsButtonKind::Danger,
            true,
            self.hover_value(disconnect_key),
            |this, _, _, cx| this.cloud_sync_request_disconnect(cx),
            cx,
        ));
        let storage_row = setting_row_custom(
            s,
            storage_info,
            h_flex().items_center().gap(px(8.)).children(storage_controls),
        );
        let storage_section = section("当前存储", s, vec![storage_row]);

        // ---- 我的图库 ----
        let auto_key = "set:cloud:auto-sync";
        let auto_row = setting_row_clickable_custom(
            s,
            auto_key,
            row_info(
                s,
                "自动同步",
                Some("剪藏、批注和图片有变化时，自动同步到其他电脑。".to_string()),
            ),
            ink_switch(s, enabled),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.cloud_sync_toggle_auto(cx);
        }));

        let mut status_controls: Vec<Stateful<Div>> = Vec::new();
        if let Some(primary) = actions.primary {
            match primary {
                CloudDailyPrimaryAction::SyncNow { enabled: can_sync } => {
                    let key = "set:cloud:sync";
                    status_controls.push(cloud_button(
                        s,
                        key,
                        "立即同步",
                        SettingsButtonKind::Ghost,
                        can_sync,
                        self.hover_value(key),
                        |this, _, _, cx| this.cloud_sync_sync_now(cx),
                        cx,
                    ));
                }
                CloudDailyPrimaryAction::RecheckQuota => {
                    let key = "set:cloud:recheck";
                    status_controls.push(cloud_button(
                        s,
                        key,
                        "重新检查",
                        SettingsButtonKind::Secondary,
                        true,
                        self.hover_value(key),
                        |this, _, _, cx| this.cloud_sync_sync_now(cx),
                        cx,
                    ));
                }
                CloudDailyPrimaryAction::RepairCredentials => {
                    let key = "set:cloud:repair";
                    status_controls.push(cloud_button(
                        s,
                        key,
                        "更新凭据",
                        SettingsButtonKind::Secondary,
                        true,
                        self.hover_value(key),
                        |this, _, _, cx| this.cloud_sync_open_repair(cx),
                        cx,
                    ));
                }
                CloudDailyPrimaryAction::ViewConflict => {
                    let key = "set:cloud:conflicts";
                    status_controls.push(cloud_button(
                        s,
                        key,
                        "查看冲突",
                        SettingsButtonKind::Secondary,
                        true,
                        self.hover_value(key),
                        |this, _, _, cx| this.cloud_sync_view_conflict(cx),
                        cx,
                    ));
                }
            }
        }
        if let Some(label) = if quota_blocked {
            Some(daily_pause_toggle_label(true, paused))
        } else {
            actions.toggle_pause_label
        } {
            let key = "set:cloud:pause";
            status_controls.push(cloud_button(
                s,
                key,
                label,
                SettingsButtonKind::Ghost,
                true,
                self.hover_value(key),
                // 阻塞且未暂停时走手动重试（同 RetryNow，不改 paused）；真暂停/正常态才切换暂停。
                |this, _, _, cx| this.cloud_sync_scope_pause_resume(cx),
                cx,
            ));
        }
        let status_row = setting_row_custom(
            s,
            h_flex().flex_1().min_w(px(0.)).child(
                div()
                    .text_size(px(13.))
                    .text_color(if warn { s.warn_text } else { s.text })
                    .child(status_line),
            ),
            h_flex().items_center().gap(px(8.)).children(status_controls),
        );

        let library_section = section(
            "我的图库",
            s,
            vec![div().child(auto_row), status_row],
        );
        let scope_section = self.scope_running_section(s, cx);
        let first_sync_section = self.scope_first_sync_section(s, cx);

        // ---- 最近同步记录 ----
        let log_entries: Vec<_> = self
            .cloud_sync
            .recent_log
            .iter()
            .rev()
            .take(6)
            .cloned()
            .collect();
        let record_rows: Vec<Div> = if log_entries.is_empty() {
            vec![div()
                .py(px(12.))
                .text_size(px(12.))
                .text_color(s.text2)
                .child("暂无同步记录，有新改动时会自动同步。")]
        } else {
            log_entries
                .into_iter()
                .map(|entry| {
                    let summary = if entry.summary.trim().is_empty() {
                        "已同步".to_string()
                    } else {
                        entry.summary.trim().to_string()
                    };
                    let time = format_sync_time(entry.at_ms, now_ms);
                    let meta = if time.is_empty() {
                        "本机".to_string()
                    } else {
                        format!("本机 · {time}")
                    };
                    h_flex()
                        .w_full()
                        .min_h(px(35.))
                        .py(px(7.))
                        .items_center()
                        .justify_between()
                        .gap(px(9.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(12.))
                                .text_color(s.text)
                                .child(summary),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(s.text2)
                                .child(meta),
                        )
                })
                .collect()
        };
        let records_section = section("最近同步记录", s, record_rows);

        // ---- 底部：30 天版本保留 + 版本历史入口 ----
        let history_key = "set:cloud:history";
        let history_btn = cloud_button(
            s,
            history_key,
            "查看版本历史",
            SettingsButtonKind::Ghost,
            true,
            self.hover_value(history_key),
            |this, _, _, cx| this.open_cloud_version_history(cx),
            cx,
        )
        .track_focus(&self.cloud_history_settings_focus);
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .child(
                div().flex_1().min_w(px(0.)).child(muted_note(
                    s,
                    "修改前的版本会保留 30 天，可在阅读器中恢复。",
                )),
            )
            .child(history_btn);

        v_flex()
            .gap(px(15.))
            .child(storage_section)
            .child(library_section)
            .child(scope_section)
            .when(first_sync_section.is_some(), |d| {
                d.child(first_sync_section.unwrap_or_else(|| div()))
            })
            .child(records_section)
            .child(footer)
    }
}
