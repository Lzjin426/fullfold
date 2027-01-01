//! 设置 → 云同步：本机非空选择、加入确认、同步方式三选与断开页。

use crate::state::cloud_sync::{CloudSyncMergeOutcome, CloudSyncSyncMode};

use super::cloud_sync::*;
use super::cloud_sync_merge::merge_progress_text;
use super::cloud_sync_summary::{CloudConnectionStatus, CloudConnectionSummary};
use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn render_cloud_local_choice(
        &mut self,
        s: &SettingsStyle,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let summary = self.cloud_sync.local_summary.clone().unwrap_or_default();
        let cloud_active = self
            .cloud_sync
            .inspection
            .as_ref()
            .and_then(|value| value.active_items)
            .unwrap_or(0);
        let cloud_trashed = self
            .cloud_sync
            .inspection
            .as_ref()
            .and_then(|value| value.trashed_items)
            .unwrap_or(0);
        let (lib_name, _) = self.cloud_local_names();
        let pending = self.cloud_sync.merge_preview_pending
            || self.cloud_sync.merge_apply_pending
            || self.cloud_sync.run.pending;
        let merge_error = self.cloud_sync.merge_error.clone();
        let progress = self.cloud_sync.merge_progress.clone();

        let header = v_flex()
            .w_full()
            .gap(px(4.))
            .child(cloud_heading(s, ct("本机已有内容，如何处理？")));
        let intro = ctf(
            "云端图库有 {} 条{}。本机「{}」有 {} 条内容，回收站 {} 条留在原库。",
            &[
                ("0", format!("{cloud_active}")),
                (
                    "1",
                    if cloud_trashed > 0 {
                        ctf("（云端回收站 {} 条）", &[("0", format!("{cloud_trashed}"))])
                    } else {
                        String::new()
                    },
                ),
                ("2", lib_name.clone()),
                ("3", format!("{}", summary.active_items)),
                ("4", format!("{}", summary.trashed_items)),
            ],
        );
        let merge_id = "set:conn:cloud:local-merge";
        let separate_id = "set:conn:cloud:local-separate";
        let merge_card = self
            .cloud_option_card(
                s,
                merge_id,
                IconName::Download,
                ct("合并到云端图库"),
                ct("先下载云端图库，再把本机内容并入新的本地图库。相同条目跳过，冲突保留双方（本机版本另存为新条目）。下一步先看合并预览，不会上传。"),
                !pending,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.cloud_sync.run.pending
                    || this.cloud_sync.merge_preview_pending
                    || this.cloud_sync.merge_apply_pending
                {
                    return;
                }
                this.cloud_sync_start_merge_preview(cx);
            }));
        let separate_card = self
            .cloud_option_card(
                s,
                separate_id,
                IconName::Plus,
                ct("不合并，另建空图库"),
                ctf(
                    "另选空位置，只下载云端图库；原图库「{}」完整保留，可继续使用或作为恢复副本。",
                    &[("0", lib_name.clone())],
                ),
                !pending,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if this.cloud_sync.run.pending
                    || this.cloud_sync.merge_preview_pending
                    || this.cloud_sync.merge_apply_pending
                {
                    return;
                }
                this.cloud_sync_choose_no_merge(window, cx);
            }));
        let mut root = cloud_page_stack()
            .child(header)
            .child(self.cloud_info_surface(s, vec![cloud_note(s, intro)]))
            .child(merge_card)
            .child(separate_card)
            .child(cloud_note(
                s,
                ctf(
                    "无论合并还是单独下载，原图库「{}」都完整保留，可继续使用或作为恢复副本。本机删除不会传到云端，云端已删除的条目不恢复。",
                    &[("0", lib_name.clone())],
                ),
            ));
        if self.cloud_sync.run.pending {
            root = root.child(cloud_progress_block(
                s,
                self.palette.accent,
                self.cloud_sync.run.progress.as_ref(),
                ct("正在收发图库更新…"),
            ));
        } else if pending {
            let text = progress
                .as_ref()
                .map(|value| merge_progress_text(value))
                .unwrap_or_else(|| ct("正在只读下载云端图库并生成预览…"));
            root = root.child(cloud_note(s, text));
        }
        if let Some(error) = merge_error {
            let retry_id = "set:conn:cloud:local-merge-retry";
            root = root
                .child(cloud_danger(s, error))
                .child(
                    h_flex().w_full().justify_end().child(
                        self.cloud_hover_button(
                            s,
                            retry_id,
                            SettingsButtonKind::Primary,
                            ct("重新预览"),
                            !pending,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_start_merge_preview(cx);
                        })),
                    ),
                );
        }
        let back_id = "set:conn:cloud:local-back";
        root.child(
            h_flex().w_full().justify_end().child(
                self.cloud_hover_button(
                    s,
                    back_id,
                    SettingsButtonKind::Secondary,
                    ct("上一步"),
                    !pending,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync.page = crate::state::cloud_sync::CloudSyncPage::ChooseLibrary;
                    this.cloud_sync.merge_error = None;
                    cx.notify();
                })),
            ),
        )
    }

    pub(super) fn render_cloud_join_confirm(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let (lib_name, _) = self.cloud_local_names();
        let cloud_active = self
            .cloud_sync
            .inspection
            .as_ref()
            .and_then(|value| value.active_items)
            .unwrap_or(0);
        let cloud_trashed = self
            .cloud_sync
            .inspection
            .as_ref()
            .and_then(|value| value.trashed_items)
            .unwrap_or(0);
        let pending = self.cloud_sync.run.pending;
        let progress = self.cloud_sync.run.progress.clone();
        let error = self.cloud_sync.run.error.clone();
        let body = ctf(
            "本机「{}」为空。将只读下载云端的 {} 条内容到这台电脑，之后两台电脑同步同一份图库。",
            &[("0", lib_name.clone()), ("1", format!("{cloud_active}"))],
        );
        let detail = if cloud_trashed > 0 {
            ctf(
                "云端回收站另有 {} 条，不会下载到这台电脑。只读下载不会覆盖云端或原图库。",
                &[("0", format!("{cloud_trashed}"))],
            )
        } else {
            ct("只读下载不会覆盖云端或原图库；云端与本机已有内容都不会被修改。")
        };
        let mut root = cloud_page_stack()
            .child(cloud_heading(s, ct("加入已有云端图库？")))
            .child(self.cloud_info_surface(
                s,
                vec![cloud_note(s, body), cloud_note(s, detail)],
            ));
        if pending {
            root = root.child(cloud_progress_block(
                s,
                self.palette.accent,
                progress.as_ref(),
                ct("正在从云端只读下载…"),
            ));
        }
        if let Some(error) = error {
            root = root.child(cloud_danger(s, error));
        }
        let cancel_id = "set:conn:cloud:join-cancel";
        let confirm_id = "set:conn:cloud:join-confirm";
        root.child(
            h_flex()
                .w_full()
                .justify_end()
                .gap(px(8.))
                .child(
                    self.cloud_hover_button(
                        s,
                        cancel_id,
                        SettingsButtonKind::Secondary,
                        ct("取消"),
                        !pending,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_cancel_join_confirm(cx);
                    })),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        confirm_id,
                        SettingsButtonKind::Primary,
                        ct("加入并下载"),
                        !pending,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_confirm_join_run(cx);
                    })),
                ),
        )
    }

    pub(super) fn render_cloud_sync_choice(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let profile = self.cloud_sync.profile.clone().unwrap_or_default();
        let merge_result = self.cloud_sync.merge_result.clone();
        let is_merge = self.cloud_sync.sync_choice_is_merge || merge_result.is_some();
        let (lib_name, _) = self.cloud_local_names();
        let merge_name = merge_result
            .as_ref()
            .map(|result| result.merge_library_name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| lib_name.clone());
        let outcome: Option<(CloudSyncMergeOutcome, Option<usize>)> = match &merge_result {
            Some(result) => Some((
                CloudSyncMergeOutcome::from_result(result),
                Some(result.preview.cloud_active_items),
            )),
            None if is_merge => profile
                .last_merge
                .as_ref()
                .map(|outcome| (outcome.clone(), None)),
            None => None,
        };
        let top_text = if is_merge {
            if merge_name.trim().is_empty() {
                ct("合并图库已在本机准备好")
            } else {
                ctf("合并图库已在本机准备好 · {}", &[("0", merge_name.clone())])
            }
        } else {
            ctf("已连接 · {}", &[("0", lib_name.clone())])
        };
        let mut root = cloud_page_stack().child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(7.))
                .child(icon_el(IconName::CircleCheck, 16., s.ok_dot))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.ok_dot)
                        .child(top_text),
                ),
        );
        root = root.child(self.cloud_connection_summary(
            s,
            CloudConnectionSummary::from_profile(&profile),
            if is_merge { CloudConnectionStatus::MergeReady } else { CloudConnectionStatus::Connected },
            cx,
        ));
        if let Some((outcome, cloud_active)) = outcome {
            let mut lines = vec![cloud_strong(
                s,
                ctf(
                    "本机合并完成，新增 {} 条，跳过 {} 条完全相同的内容。原图库「{}」完整保留。",
                    &[
                        ("0", format!("{}", outcome.imported_items)),
                        ("1", format!("{}", outcome.skipped_identical)),
                        ("2", outcome.source_library_name.clone()),
                    ],
                ),
            )];
            if let Some(active) = cloud_active {
                lines.push(cloud_note(
                    s,
                    ctf("云端原有 {} 条未修改。", &[("0", format!("{active}"))]),
                ));
            }
            lines.push(cloud_note(
                s,
                ctf(
                    "选择自动同步会立即上传新增的 {} 条；选择手动同步，等点击「立即同步」再上传。",
                    &[("0", format!("{}", outcome.imported_items))],
                ),
            ));
            root = root.child(self.cloud_info_surface(s, lines));
        }
        let hero = if is_merge {
            cloud_heading(s, ct("让这台电脑自动收发更新"))
        } else {
            cloud_heading(s, ct("让这台电脑自动收发更新"))
        };
        let hero_note = cloud_note(s, ct("在另一台电脑上也开启自动同步，就不用手动刷新。"));
        root = root.child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(12.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(4.))
                        .child(hero)
                        .child(hero_note),
                )
                .child(cloud_icon_tile(&p, s, IconName::Cloud, 40.)),
        );
        let explain = cloud_surface(s)
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(10.))
                    .py(px(10.))
                    .child(icon_el(IconName::KeyRound, 16., s.text2))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(cloud_strong(s, ct("系统安全保存")))
                            .child(cloud_note(
                                s,
                                ct("允许系统在本机保存凭据，重启后仍能自动连接。"),
                            )),
                    ),
            )
            .child(cloud_divider(s))
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(10.))
                    .py(px(10.))
                    .child(icon_el(IconName::RefreshCw, 16., s.text2))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(cloud_strong(s, ct("自动同步")))
                            .child(cloud_note(
                                s,
                                ct("本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新。"),
                            )),
                    ),
            );
        root = root
            .child(explain)
            .child(cloud_note(
                s,
                ct("仅本次自动同步和手动模式均不保存凭据，重启需重输。手动模式需点击「立即同步」。"),
            ));
        if self.cloud_sync.run.pending {
            root = root.child(cloud_progress_block(
                s,
                p.accent,
                self.cloud_sync.run.progress.as_ref(),
                ct("正在收发图库更新…"),
            ));
        }
        let manual_id = "set:conn:cloud:mode-manual";
        let session_id = "set:conn:cloud:mode-session";
        let secure_id = "set:conn:cloud:mode-secure";
        root.child(
            h_flex()
                .w_full()
                .justify_end()
                .gap(px(10.))
                .child(
                    self.cloud_hover_button(
                        s,
                        manual_id,
                        SettingsButtonKind::Ghost,
                        ct("手动同步"),
                        true,
                        cx,
                    )
                    .w(px(96.))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_apply_sync_mode(CloudSyncSyncMode::Manual, cx);
                    })),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        session_id,
                        SettingsButtonKind::Secondary,
                        ct("仅本次自动同步"),
                        true,
                        cx,
                    )
                    .w(px(156.))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_apply_sync_mode(CloudSyncSyncMode::AutoSession, cx);
                    })),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        secure_id,
                        SettingsButtonKind::Primary,
                        ct("保持连接并自动同步"),
                        true,
                        cx,
                    )
                    .w(px(184.))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_apply_sync_mode(CloudSyncSyncMode::AutoWithSecure, cx);
                    })),
                ),
        )
    }

    pub(super) fn render_cloud_disconnected(
        &mut self,
        s: &SettingsStyle,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let auto_willing = self
            .cloud_sync
            .profile
            .as_ref()
            .is_some_and(|profile| profile.auto_sync);
        let deleting = self.cloud_sync.credential_deleting;
        let credential_error = self.cloud_sync.credential_error.clone();
        let notice = self.cloud_sync.credential_notice.clone();
        let body = ct("本机和云端的内容都已保留。已移除本机授权，更新已暂停。");
        let next = if auto_willing {
            ct("重新连接后将恢复自动同步。")
        } else {
            ct("重新连接后仍为手动同步。")
        };
        let mut root = cloud_page_stack()
            .child(cloud_heading(s, ct("已断开连接")))
            .child(self.cloud_info_surface(
                s,
                vec![cloud_note(s, body), cloud_note(s, next)],
            ));
        if deleting {
            root = root.child(cloud_note(s, ct("正在移除系统安全存储中的本机凭据…")));
        }
        if let Some(error) = credential_error {
            root = root.child(cloud_danger(s, error));
        }
        if let Some(notice) = notice {
            root = root.child(cloud_danger(s, notice));
        }
        let other_id = "set:conn:cloud:other-connection";
        let reconnect_id = "set:conn:cloud:reconnect";
        root.child(
            h_flex()
                .w_full()
                .justify_end()
                .gap(px(8.))
                .child(
                    self.cloud_hover_button(
                        s,
                        other_id,
                        SettingsButtonKind::Secondary,
                        ct("选择其他连接方式"),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.cloud_sync_choose_other_connection(window, cx);
                    })),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        reconnect_id,
                        SettingsButtonKind::Primary,
                        ct("重新连接"),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.cloud_sync_begin_reconnect(window, cx);
                    })),
                ),
        )
    }
}
