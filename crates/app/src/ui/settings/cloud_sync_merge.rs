//! 设置 → 云同步：合并预览与合并准备（两次确认中的第一次只在本机准备）。

use fullfold_core::CloudSyncMergeProgress;

use super::cloud_sync::*;
use super::rows::*;
use super::*;

pub(super) fn merge_progress_text(progress: &CloudSyncMergeProgress) -> String {
    match progress {
        CloudSyncMergeProgress::DownloadingCloud { batches, changes } => ctf(
            "正在只读下载云端图库（已下载 {} 批 · {} 项变更）…",
            &[
                ("0", format!("{batches}")),
                ("1", format!("{changes}")),
            ],
        ),
        CloudSyncMergeProgress::ReadingLocal => ct("正在读取本机原图库内容…"),
        CloudSyncMergeProgress::Importing { done, total } => ctf(
            "正在生成合并图库（已导入 {} / {} 条）…",
            &[("0", format!("{done}")), ("1", format!("{total}"))],
        ),
        CloudSyncMergeProgress::Prepared => ct("本机合并图库已准备好，正在切换图库…"),
    }
}

const CLOUD_MERGE_VIEWPORT_H: f32 = 460.0;

fn merge_preview_shell(
    header: impl IntoElement,
    body: impl IntoElement,
    footer: impl IntoElement,
) -> Div {
    v_flex()
        .w_full()
        .min_w(px(0.))
        .h(px(CLOUD_MERGE_VIEWPORT_H))
        .gap(px(10.))
        .pt(px(2.))
        .child(header)
        .child(
            v_flex()
                .id("set:conn:cloud:merge-scroll")
                .w_full()
                .min_w(px(0.))
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scrollbar()
                .pr(px(4.))
                .child(body),
        )
        .child(footer)
}

impl AppView {
    pub(super) fn render_cloud_merge_preview(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let preview = self.cloud_sync.merge_preview.clone();
        let pending = self.cloud_sync.merge_preview_pending || self.cloud_sync.merge_apply_pending;
        let error = self.cloud_sync.merge_error.clone();
        let progress = self.cloud_sync.merge_progress.clone();
        let Some(preview) = preview else {
            let cancel_id = "set:conn:cloud:merge-cancel";
            let retry_id = "set:conn:cloud:merge-retry";
            let header = v_flex()
                .w_full()
                .min_w(px(0.))
                .child(cloud_heading(s, ct("合并预览")));
            let cancel_btn = self
                .cloud_hover_button(
                    s,
                    cancel_id,
                    SettingsButtonKind::Secondary,
                    ct("取消"),
                    !self.cloud_sync.merge_apply_pending,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_cancel_merge(cx);
                }));
            if let Some(error) = error {
                let body = v_flex()
                    .w_full()
                    .gap(px(8.))
                    .child(cloud_danger(s, error))
                    .child(cloud_note(
                        s,
                        ct("请检查连接与目录后重试；预览和下载都不会写入云端。"),
                    ));
                let footer = h_flex()
                    .id("set:conn:cloud:merge-footer")
                    .w_full()
                    .flex_shrink_0()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        self.cloud_hover_button(
                            s,
                            cancel_id,
                            SettingsButtonKind::Secondary,
                            ct("取消"),
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_cancel_merge(cx);
                        })),
                    )
                    .child(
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
                    );
                return merge_preview_shell(header, body, footer);
            }
            let loading = progress
                .as_ref()
                .map(merge_progress_text)
                .unwrap_or_else(|| ct("正在只读下载云端图库并生成预览…"));
            let body = v_flex()
                .w_full()
                .gap(px(8.))
                .child(cloud_note(s, loading))
                .child(cloud_note(
                    s,
                    ct("首次需下载完整云端图库，可能耗时较长；预览不会写入云端。"),
                ));
            let footer = h_flex()
                .id("set:conn:cloud:merge-footer")
                .w_full()
                .flex_shrink_0()
                .justify_end()
                .child(cancel_btn);
            return merge_preview_shell(header, body, footer);
        };

        let header = h_flex()
            .w_full()
            .min_w(px(0.))
            .items_start()
            .justify_between()
            .gap(px(12.))
            .child(cloud_heading(s, ct("合并预览")))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.ok_dot)
                    .child(ctf(
                        "预计上传 {} 条 · 约 {}",
                        &[
                            ("0", format!("{}", preview.upload_items)),
                            ("1", format_cloud_bytes(preview.upload_bytes)),
                        ],
                    )),
            );
        let summary = ctf(
            "云端图库 {} 条，本机「{}」{} 条。另有 {} 条在回收站，留在原库，不并入。",
            &[
                ("0", format!("{}", preview.cloud_active_items)),
                ("1", preview.source_library_name.clone()),
                ("2", format!("{}", preview.source_active_items)),
                ("3", format!("{}", preview.source_trashed_items)),
            ],
        );
        let mut counts = cloud_surface(s);
        let rows: [(&str, Option<String>, usize); 4] = [
            ("直接新增", None, preview.direct_new),
            (
                "同一条目内容不同",
                Some(ct("保留云端原条目，本机版本另存为新条目。")),
                preview.same_id_conflict_rekey,
            ),
            (
                "云端曾清空，本机仍保留",
                Some(ct("另存为新条目，不恢复云端原条目。")),
                preview.cloud_purged_rekey,
            ),
            ("完全相同，跳过", None, preview.identical_skipped),
        ];
        for (index, (title, note, count)) in rows.into_iter().enumerate() {
            if index > 0 {
                counts = counts.child(cloud_divider(s));
            }
            let mut text = v_flex().flex_1().min_w(px(0.)).gap(px(2.)).child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text_strong)
                    .child(ct(title)),
            );
            if let Some(note) = note {
                text = text.child(cloud_note(s, note));
            }
            counts = counts.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .py(px(8.))
                    .child(text)
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(ctf("{0} 条", &[("0", format!("{count}"))])),
                    ),
            );
        }

        let details = ctf(
            "疑似同内容但编号不同：{} 组（均保留，不重复计数）。文件夹：同路径复用 {} 个，缺少新建 {} 个。标签：并集新增 {} 个，样式变化（取较新版本）{} 个。",
            &[
                ("0", format!("{}", preview.suspected_duplicate_groups)),
                ("1", format!("{}", preview.folders_reused)),
                ("2", format!("{}", preview.folders_created)),
                ("3", format!("{}", preview.tags_added)),
                ("4", format!("{}", preview.tag_styles_changed)),
            ],
        );
        let upload = ctf(
            "预计上传 {} 条 · 约 {} · 分 {} 批上传。",
            &[
                ("0", format!("{}", preview.upload_items)),
                ("1", format_cloud_bytes(preview.upload_bytes)),
                ("2", format!("{}", preview.upload_batches)),
            ],
        );
        let rules = ct("本机删除不会向云端传播，云端已删除的条目不复活；沿用现有同步格式。");
        let info = cloud_surface(s)
            .px(px(12.))
            .py(px(9.))
            .gap(px(4.))
            .child(cloud_strong(
                s,
                ct("先在本机合并，下一步再选择上传方式"),
            ))
            .child(cloud_note(
                s,
                ctf(
                    "预览、下载和本机合并都不写云端。原图库「{}」完整保留，云端原有 {} 条不会被覆盖或删除。",
                    &[
                        ("0", preview.source_library_name.clone()),
                        ("1", format!("{}", preview.cloud_active_items)),
                    ],
                ),
            ))
            .child(cloud_note(
                s,
                ct("首次需下载完整云端图库，可能耗时较长。之后分批上传，中断可继续同一次合并。已上传的内容不会自动撤回，云端无法一键回滚。"),
            ));

        let mut body = v_flex()
            .w_full()
            .min_w(px(0.))
            .gap(px(8.))
            .child(cloud_note(s, summary));
        if preview.cloud_trashed_items > 0 {
            body = body.child(cloud_note(
                s,
                ctf(
                    "云端回收站另有 {} 条，不会计为活跃内容。",
                    &[("0", format!("{}", preview.cloud_trashed_items))],
                ),
            ));
        }
        body = body
            .child(counts)
            .child(cloud_note(s, details))
            .child(cloud_note(s, upload));
        if preview.oversized_items > 0 {
            body = body.child(cloud_danger(
                s,
                ctf(
                    "预计有 {} 条超过服务限制，上传时会保留原件并列入待上传清单。",
                    &[("0", format!("{}", preview.oversized_items))],
                ),
            ));
        }
        body = body.child(cloud_note(s, rules)).child(info);
        if let Some(error) = error {
            body = body.child(cloud_danger(s, error));
        }
        let cancel_id = "set:conn:cloud:merge-cancel";
        let apply_id = "set:conn:cloud:merge-apply";
        let footer = h_flex()
            .id("set:conn:cloud:merge-footer")
            .w_full()
            .flex_shrink_0()
            .justify_end()
            .gap(px(8.))
            .child(
                self.cloud_hover_button(
                    s,
                    cancel_id,
                    SettingsButtonKind::Secondary,
                    ct("取消"),
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_cancel_merge(cx);
                })),
            )
            .child(
                self.cloud_hover_button(
                    s,
                    apply_id,
                    SettingsButtonKind::Primary,
                    ct("开始合并"),
                    !pending,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_start_merge_apply(cx);
                })),
            );
        merge_preview_shell(header, body, footer)
    }

    pub(super) fn render_cloud_merge_preparing(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let progress = self.cloud_sync.merge_progress.clone();
        let error = self.cloud_sync.merge_error.clone();
        let source_name = self
            .cloud_sync
            .merge_preview
            .as_ref()
            .map(|preview| preview.source_library_name.clone())
            .filter(|name| !name.trim().is_empty())
            .or_else(|| self.lib.as_ref().map(|info| info.name.clone()))
            .unwrap_or_default();
        let upload_items = self
            .cloud_sync
            .merge_preview
            .as_ref()
            .map(|preview| preview.upload_items);
        let subtitle = if source_name.trim().is_empty() {
            ct("原图库可继续使用。准备期间不会写入云端。")
        } else {
            ctf(
                "原图库「{}」可继续使用。准备期间不会写入云端。",
                &[("0", source_name)],
            )
        };
        let (active_step, done_all) = match &progress {
            None | Some(CloudSyncMergeProgress::DownloadingCloud { .. }) => (0usize, false),
            Some(CloudSyncMergeProgress::ReadingLocal) => (1, false),
            Some(CloudSyncMergeProgress::Importing { .. }) => (2, false),
            Some(CloudSyncMergeProgress::Prepared) => (3, true),
        };
        let steps = ["下载云端图库", "读本机内容", "生成合并图库", "准备完成"];
        let mut card = cloud_surface(s);
        for (index, title) in steps.into_iter().enumerate() {
            if index > 0 {
                card = card.child(cloud_divider(s));
            }
            let done = done_all || index < active_step;
            let active = !done && index == active_step;
            let (icon, color, status) = if done {
                (IconName::CircleCheck, s.ok_dot, ct("已完成"))
            } else if active {
                (IconName::RefreshCw, s.text_strong, ct("进行中"))
            } else {
                (IconName::Info, s.text3, ct("等待中"))
            };
            card = card.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .py(px(10.))
                    .child(icon_el(icon, 16., color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(if done || active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if done || active { s.text_strong } else { s.text2 })
                            .child(ct(title)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(color)
                            .child(status),
                    ),
            );
        }
        let progress_line = match &progress {
            Some(progress) => merge_progress_text(progress),
            None => ct("正在准备本机合并图库…"),
        };
        let mut root = cloud_page_stack()
            .child(cloud_heading(s, ct("正在本机准备合并图库")))
            .child(cloud_note(s, subtitle))
            .child(card)
            .child(cloud_note(s, progress_line));
        if let Some(count) = upload_items {
            root = root.child(cloud_note(
                s,
                ctf(
                    "准备好后再选择同步方式，新增的 {} 条内容才会上传。",
                    &[("0", format!("{count}"))],
                ),
            ));
        } else {
            root = root.child(cloud_note(
                s,
                ct("准备好后再选择同步方式，新增内容才会上传。"),
            ));
        }
        if let Some(error) = error {
            let back_id = "set:conn:cloud:merge-prepare-back";
            let retry_id = "set:conn:cloud:merge-prepare-retry";
            root = root.child(cloud_danger(s, error)).child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        self.cloud_hover_button(
                            s,
                            back_id,
                            SettingsButtonKind::Secondary,
                            ct("返回"),
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_cancel_merge(cx);
                        })),
                    )
                    .child(
                        self.cloud_hover_button(
                            s,
                            retry_id,
                            SettingsButtonKind::Primary,
                            ct("重试"),
                            !self.cloud_sync.merge_apply_pending,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_start_merge_preview(cx);
                        })),
                    ),
            );
        } else {
            let cancel_id = "set:conn:cloud:merge-cancel";
            root = root.child(
                h_flex().w_full().justify_end().child(
                    self.cloud_hover_button(
                        s,
                        cancel_id,
                        SettingsButtonKind::Secondary,
                        ct("取消"),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_cancel_merge(cx);
                    })),
                ),
            );
        }
        root
    }
}
