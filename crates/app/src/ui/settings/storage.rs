//! 「设置 → 存储与数据」：当前资料库、外部图库入口、图库显示、磁盘空间明细与安全清理。

use super::rows::*;
use super::*;
use crate::api::DiskSpaceReport;
use crate::bg::Job;
use crate::state::storage::{trash_usage_summary, StorageConfirmKind};
use crate::video_intake;

/// 危险确认按钮外层焦点环（默认停在取消，回车不误删）。
fn confirm_focus_ring(focused: bool, s: &SettingsStyle, button: impl IntoElement) -> Div {
    div()
        .rounded(px(CONTROL_RADIUS + 2.))
        .p(px(2.))
        .when(focused, |ring| ring.bg(s.border_focus))
        .child(button)
}

/// 单行构成明细（只读）。
fn breakdown_row(
    s: &SettingsStyle,
    label: &'static str,
    bytes: u64,
    note: Option<&'static str>,
    auto_managed: bool,
) -> Div {
    let mut left = h_flex().items_center().gap(px(6.)).child(
        div()
            .text_size(px(12.))
            .text_color(s.text)
            .child(crate::i18n::t(label)),
    );
    if auto_managed {
        left = left.child(
            div()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(crate::palette::RADIUS_CHIP))
                .bg(s.hover)
                .text_size(px(10.5))
                .text_color(s.text2)
                .child(crate::i18n::t("自动管理")),
        );
    }
    let mut col = v_flex().flex_1().min_w(px(0.)).gap(px(1.)).child(left);
    if let Some(note) = note {
        col = col.child(
            div()
                .text_size(px(10.5))
                .line_height(relative(1.35))
                .text_color(s.text3)
                .child(crate::i18n::t(note)),
        );
    }
    h_flex()
        .items_start()
        .justify_between()
        .gap(px(10.))
        .child(col)
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text2)
                .child(video_intake::bytes_label(bytes)),
        )
}

/// 磁盘空间构成条：七类占顶部总量（不含回收站）。
fn usage_bar(s: &SettingsStyle, p: &crate::palette::Palette, r: &DiskSpaceReport) -> Div {
    let total = r.total_bytes.max(1) as f32;
    let frac = |bytes: u64| (bytes as f32 / total).clamp(0.0, 1.0);
    let mut bar = h_flex()
        .w_full()
        .h(px(7.))
        .rounded(px(4.))
        .overflow_hidden()
        .bg(s.hover);
    let segments = [
        (r.clipped_video_bytes, p.accent),
        (r.web_clip_bytes, s.warn_text),
        (r.local_images_bytes, s.ok_dot),
        (r.external_cache_bytes, s.text2),
        (r.redundant_cache_bytes, s.danger),
        (r.library_thumbs_bytes, s.text3),
        (r.library_records_bytes, s.border_focus),
    ];
    let mut visible = segments
        .into_iter()
        .filter(|(bytes, _)| *bytes > 0)
        .peekable();
    let mut first = true;
    while let Some((bytes, color)) = visible.next() {
        bar = bar.child(
            div()
                .h_full()
                .w(relative(frac(bytes)))
                .bg(color)
                .when(first, |d| d.rounded_l(px(4.)))
                .when(visible.peek().is_none(), |d| d.rounded_r(px(4.))),
        );
        first = false;
    }
    bar
}

impl AppView {
    pub(super) fn render_settings_storage(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let lib_name = self
            .lib
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| crate::i18n::t("未打开储存库").to_string());
        let lib_root = self.lib.as_ref().map(|l| l.root.clone());
        let lib_root_display = lib_root
            .as_ref()
            .map(|r| r.display().to_string())
            .unwrap_or_else(|| crate::i18n::t("请选择或新建一个本地储存库").to_string());
        let open_lib_hover = self.hover_value("set:store:open-lib");
        let switch_hover = self.hover_value("set:store:switch");
        let rescan_hover = self.hover_value("set:store:rescan");
        let logs_hover = self.hover_value("set:store:logs");
        let external_hover = self.hover_value("set:store:external");
        let lib_root_click = lib_root.clone();

        // ---- 1. 当前资料库 ----
        let mut lib_ctl = h_flex().items_center().gap(px(6.));
        if lib_root.is_some() {
            lib_ctl = lib_ctl.child(
                small_button(
                    &s,
                    "set:store:open-lib",
                    crate::i18n::t("打开位置"),
                    open_lib_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:store:open-lib", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                    if let Some(root) = &lib_root_click {
                        reveal_in_file_manager(root);
                    }
                })),
            );
        }
        lib_ctl = lib_ctl
            .child(
                ghost_button(
                    &s,
                    "set:store:rescan",
                    crate::i18n::t("重新扫描"),
                    rescan_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:store:rescan", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.show_notice(crate::i18n::t("正在重新扫描储存库…").into());
                    this.bg.send(Job::Rescan);
                    cx.notify();
                })),
            )
            .child(
                small_button(
                    &s,
                    "set:store:switch",
                    crate::i18n::t("切换资料库"),
                    switch_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:store:switch", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_settings(window, cx);
                    this.open_welcome(true);
                    cx.notify();
                })),
            );

        let lib_row = setting_row_custom(
            &s,
            app_row_info_icon(&s, IconName::HardDrive, lib_name, [lib_root_display]),
            lib_ctl,
        );
        let external_btn = small_button(
            &s,
            "set:store:external",
            crate::i18n::t("浏览所有来源"),
            external_hover,
        )
        .child(icon_el(IconName::ExternalLink, 11.5, s.text2))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:store:external", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_settings(window, cx);
            this.open_external_add_menu_at(None, cx);
            cx.notify();
        }));
        let external_row = setting_row(
            &s,
            crate::i18n::t("外部图库"),
            Some(
                crate::i18n::t("Quiet、Obsidian、本机文件夹、Eagle 与 iCloud 照片（只读）")
                    .to_string(),
            ),
            external_btn,
        );
        let lib_section = section(
            crate::i18n::t("当前资料库"),
            &s,
            vec![lib_row, external_row],
        );

        // ---- 2. 图库显示：缩略图大小三档 + 侧栏显示标签 ----
        let scale = self.navigation.tile_scale;
        let active_size = if scale <= 187.0 {
            0usize
        } else if scale >= 248.0 {
            2
        } else {
            1
        };
        let mut size_seg = neutral_seg(&s);
        for (ix, (label, val, id)) in [
            (crate::i18n::t("小"), 160.0f32, "set:store:size-s"),
            (crate::i18n::t("中"), 215.0f32, "set:store:size-m"),
            (crate::i18n::t("大"), 280.0f32, "set:store:size-l"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = active_size == ix;
            let hover = self.hover_value(id);
            size_seg = size_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_tile_scale_value(val, cx);
                        cx.notify();
                    })),
            );
        }
        let size_row = setting_row(&s, crate::i18n::t("缩略图大小"), None, size_seg);

        let labels_on = self.settings.sidebar_show_tags;
        let labels_row = setting_row_clickable(
            &s,
            "set:store:labels",
            crate::i18n::t("侧栏显示标签"),
            Some(crate::i18n::t("关闭仅收起侧栏标签分组，标签数据不删除").to_string()),
            ink_switch(&s, labels_on),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.settings.sidebar_show_tags = !this.settings.sidebar_show_tags;
            this.save_preferences();
            cx.notify();
        }));
        let display_section = section(
            crate::i18n::t("图库显示"),
            &s,
            vec![size_row, div().child(labels_row)],
        );

        // ---- 3. 磁盘空间（方案 A：构成明细 + 安全清理 + 释放本地视频 + 回收站） ----
        let storage = self.storage_usage.clone();
        let breakdown_open = self.storage.breakdown_open;
        let clean_pending = self.storage.clean_pending();
        let mut space_rows: Vec<Div> = Vec::new();

        match storage.as_ref() {
            Some(r) if r.total_bytes > 0 || r.trash_count > 0 => {
                let toggle_key = "set:store:breakdown";
                let toggle_hover = self.hover_value(toggle_key);
                let toggle_label = if breakdown_open {
                    crate::i18n::t("收起空间构成")
                } else {
                    crate::i18n::t("展开空间构成")
                };
                let toggle_btn = button_shell(
                    &s,
                    toggle_key,
                    SettingsButtonKind::Ghost,
                    toggle_hover,
                    true,
                )
                .child(toggle_label)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(toggle_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_storage_breakdown(cx);
                }));
                let mut overview = v_flex()
                    .py(px(12.))
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                v_flex().gap(px(2.)).child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(s.text_strong)
                                        .child(video_intake::bytes_label(r.total_bytes)),
                                ),
                            )
                            .child(toggle_btn),
                    )
                    .child(usage_bar(&s, &p, r));
                if r.truncated {
                    overview = overview.child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.warn_text)
                            .child(crate::i18n::t(
                                "部分目录未完全统计（已达扫描上限），以上数值为已扫描部分",
                            )),
                    );
                }
                if breakdown_open {
                    overview = overview
                        .child(div().h(px(1.)).w_full().bg(s.divider))
                        .child(breakdown_row(
                            &s,
                            "剪藏离线视频",
                            r.clipped_video_bytes,
                            None,
                            false,
                        ))
                        .child(breakdown_row(
                            &s,
                            "网页快照与配图",
                            r.web_clip_bytes,
                            None,
                            false,
                        ))
                        .child(breakdown_row(
                            &s,
                            "本地图片",
                            r.local_images_bytes,
                            None,
                            false,
                        ))
                        .child(breakdown_row(
                            &s,
                            "外部图库/iCloud 临时缓存",
                            r.external_cache_bytes,
                            Some("可安全清理，下次浏览按需重载"),
                            false,
                        ))
                        .child(breakdown_row(
                            &s,
                            "冗余与残留缓存",
                            r.redundant_cache_bytes,
                            Some("可安全清理，含废弃旧实况缓存与非活动下载残片"),
                            false,
                        ))
                        .child(breakdown_row(
                            &s,
                            "主图库缩略图",
                            r.library_thumbs_bytes,
                            Some("由应用自动管理，不参与清理"),
                            true,
                        ))
                        .child(breakdown_row(
                            &s,
                            "资料库记录",
                            r.library_records_bytes,
                            None,
                            false,
                        ));
                }
                space_rows.push(overview);

                // ---- 安全清理（仅未占用、可重建的临时缓存） ----
                let clean_key = "set:store:clean";
                let clean_hover = self.hover_value(clean_key);
                let clean_enabled = !clean_pending && r.safe_cleanable_bytes > 0;
                let clean_label = if clean_pending {
                    crate::i18n::t("正在清理…")
                } else {
                    crate::i18n::t("安全清理")
                };
                let mut clean_btn = button_shell(
                    &s,
                    clean_key,
                    SettingsButtonKind::Secondary,
                    clean_hover,
                    clean_enabled,
                )
                .child(clean_label);
                if clean_enabled {
                    clean_btn = clean_btn
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(clean_key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.request_storage_safe_clean(cx);
                        }));
                }
                let clean_desc = if clean_pending {
                    crate::i18n::t("正在清理未占用的可重建缓存…").to_string()
                } else if r.safe_cleanable_bytes == 0 {
                    crate::i18n::t("当前没有可安全清理的临时缓存").to_string()
                } else {
                    crate::i18n::tf(
                        "可安全清理 {bytes} · 仅清理未占用、可重建的临时缓存",
                        &[(
                            "bytes",
                            video_intake::bytes_label(r.safe_cleanable_bytes),
                        )],
                    )
                };
                space_rows.push(setting_row(
                    &s,
                    crate::i18n::t("安全清理"),
                    Some(clean_desc),
                    clean_btn,
                ));

                // ---- 释放本地视频（二次确认，仅网页剪藏下载的离线视频） ----
                let release_count = r.releasable_videos.len();
                let release_bytes = r.releasable_video_bytes();
                let release_key = "set:store:release-videos";
                let release_hover = self.hover_value(release_key);
                let release_enabled = release_count > 0;
                let mut release_btn = button_shell(
                    &s,
                    release_key,
                    SettingsButtonKind::Secondary,
                    release_hover,
                    release_enabled,
                )
                .child(crate::i18n::t("释放本地视频"));
                if release_enabled {
                    release_btn = release_btn
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(release_key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_storage_release_confirm(cx);
                        }));
                }
                let release_desc = if release_count > 0 {
                    crate::i18n::tf(
                        "可释放 {count} 个网页剪藏离线视频（{bytes}）；本地导入原片、实况伴生与共享引用受保护",
                        &[
                            ("count", release_count.to_string()),
                            ("bytes", video_intake::bytes_label(release_bytes)),
                        ],
                    )
                } else {
                    crate::i18n::t(
                        "仅网页剪藏下载的视频可释放；本地导入原片、实况伴生与共享引用受保护",
                    )
                    .to_string()
                };
                space_rows.push(setting_row(
                    &s,
                    crate::i18n::t("释放本地视频"),
                    Some(release_desc),
                    release_btn,
                ));
            }
            _ => {
                let text = if self.storage_pending {
                    crate::i18n::t("正在统计磁盘占用…")
                } else {
                    crate::i18n::t("暂无可统计的占用")
                };
                space_rows.push(
                    v_flex()
                        .py(px(12.))
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text2)
                                .child(text),
                        )
                        .child(muted_note(
                            &s,
                            crate::i18n::t("只读统计本地文件大小，不上传、不修改任何内容"),
                        )),
                );
            }
        }

        // ---- 回收站：直显条目数与体积，查看 / 危险二次确认清空 ----
        let trash_count = storage
            .as_ref()
            .map(|r| r.trash_count)
            .unwrap_or(self.collection.counts.trashed);
        let trash_bytes = storage.as_ref().map(|r| r.trash_bytes).unwrap_or(0);
        let trash_hover = self.hover_value("set:store:trash");
        let trash_view_btn = small_button(
            &s,
            "set:store:trash",
            crate::i18n::t("查看"),
            trash_hover,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:store:trash", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_settings(window, cx);
            this.set_nav(crate::NavSel::Trash, window, cx);
            cx.notify();
        }));
        let empty_trash_key = "set:store:empty-trash";
        let empty_trash_hover = self.hover_value(empty_trash_key);
        let empty_trash_enabled = trash_count > 0;
        let mut empty_trash_btn = button_shell(
            &s,
            empty_trash_key,
            SettingsButtonKind::Danger,
            empty_trash_hover,
            empty_trash_enabled,
        )
        .child(crate::i18n::t("清空"));
        if empty_trash_enabled {
            empty_trash_btn = empty_trash_btn
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(empty_trash_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_storage_empty_trash_confirm(cx);
                }));
        }
        let trash_summary = trash_usage_summary(trash_count, trash_bytes);
        let trash_row = setting_row(
            &s,
            crate::i18n::t("回收站"),
            Some(crate::i18n::tf(
                "{summary} · 独立统计，不计入上方总量",
                &[("summary", trash_summary)],
            )),
            h_flex().items_center().gap(px(6.)).child(trash_view_btn).child(empty_trash_btn),
        );
        space_rows.push(trash_row);

        let logs_btn = ghost_button(
            &s,
            "set:store:logs",
            crate::i18n::t("打开日志文件夹"),
            logs_hover,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:store:logs", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.open_log_folder(cx);
        }));
        space_rows.push(setting_row(&s, crate::i18n::t("诊断日志"), None, logs_btn));
        let space_section = section(crate::i18n::t("磁盘空间"), &s, space_rows);

        let promise = muted_note(
            &s,
            crate::i18n::t(
                "剪藏文章、图片与批注都以普通文件保存在储存库文件夹里，随时可复制备份或整体带走。",
            ),
        );

        v_flex()
            .gap(px(SECTION_GAP))
            .child(lib_section)
            .child(display_section)
            .child(space_section)
            .child(promise)
    }

    /// 设置页内的危险二次确认层：默认聚焦取消，Esc / 点外取消，背景锁定。
    pub(super) fn render_storage_confirm_modal(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(confirm) = self.storage.confirm.clone() else {
            return div();
        };
        let busy = confirm.busy;
        let can_confirm = confirm.can_confirm();
        let cancel_focused = !confirm.confirm_focused;
        let confirm_focused = confirm.confirm_focused;

        let (title, body, ok_label, busy_label) = match &confirm.kind {
            StorageConfirmKind::ReleaseVideos { targets, bytes, .. } => {
                let title = crate::i18n::t("释放本地视频？").to_string();
                let body = crate::i18n::tf(
                    "将释放 {count} 个网页剪藏下载的离线视频，共 {bytes}。条目、封面、正文、高亮、笔记与原链接会保留，仅删除本地视频文件，之后需重新联网下载才能离线播放。本地导入原片、实况伴生与共享引用不受影响。",
                    &[
                        ("count", targets.len().to_string()),
                        ("bytes", video_intake::bytes_label(*bytes)),
                    ],
                );
                (
                    title,
                    body,
                    crate::i18n::t("释放本地视频").to_string(),
                    crate::i18n::t("正在释放…").to_string(),
                )
            }
            StorageConfirmKind::EmptyTrash { snapshot, .. } => {
                let title = crate::i18n::t("清空回收站？").to_string();
                let body = match snapshot.as_ref() {
                    Some(snapshot) if snapshot.is_empty() => {
                        crate::i18n::t("回收站为空").to_string()
                    }
                    Some(snapshot) => crate::i18n::tf(
                        "将永久删除回收站中的 {count} 项，无法恢复。",
                        &[("count", snapshot.len().to_string())],
                    ),
                    None => crate::i18n::t("正在核对整库回收站…").to_string(),
                };
                (
                    title,
                    body,
                    crate::i18n::t("清空回收站").to_string(),
                    crate::i18n::t("正在清空…").to_string(),
                )
            }
        };

        let cancel_key = "set:store:confirm-cancel";
        let ok_key = "set:store:confirm-ok";
        let cancel_hover = self.hover_value(cancel_key);
        let ok_hover = self.hover_value(ok_key);
        let mut cancel_btn = button_shell(
            s,
            cancel_key,
            SettingsButtonKind::Secondary,
            cancel_hover,
            !busy,
        )
        .child(crate::i18n::t("取消"));
        if !busy {
            cancel_btn = cancel_btn
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(cancel_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.cancel_storage_confirm(window, cx);
                }));
        }
        let mut ok_btn = button_shell(
            s,
            ok_key,
            SettingsButtonKind::Danger,
            ok_hover,
            can_confirm && !busy,
        )
        .child(if busy { busy_label } else { ok_label });
        if can_confirm && !busy {
            ok_btn = ok_btn
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(ok_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.execute_storage_confirm(cx);
                }));
        }

        let mut card = v_flex()
            .w(px(420.))
            .rounded(px(14.))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .px(px(18.))
            .pt(px(16.))
            .pb(px(14.))
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(s.text2)
                    .child(body),
            );
        if let Some(error) = confirm.error.clone() {
            card = card.child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.danger)
                    .child(error),
            );
        }
        let card = card.child(
            h_flex()
                .w_full()
                .pt(px(6.))
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(confirm_focus_ring(cancel_focused, s, cancel_btn))
                .child(confirm_focus_ring(confirm_focused, s, ok_btn)),
        );

        crate::ui::shared::modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.cancel_storage_confirm(window, cx);
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(crate::ui::shared::modal_shell::backdrop(hsla(
                0.,
                0.,
                0.,
                crate::ui::shared::modal_shell::scrim_alpha(s.is_dark),
            )))
            .child(crate::ui::shared::modal_shell::centered().child(card))
    }
}
