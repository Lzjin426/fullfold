//! 迁移弹窗主体内容（配置 / 预检 / 进度 / 结果明细）。

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::palette::{RADIUS_CARD, mix};
use crate::state::migration::*;
use crate::ui::migration::style::MigrationStyle;
use crate::ui::migration::widgets::*;
use crate::ui::widgets::{eagle_icon, icon_el};

fn phase_label(phase: &str) -> String {
    match phase {
        "scanning" => crate::i18n::t("正在准备…").to_string(),
        "copying" => crate::i18n::t("正在流式复制并计算 SHA-256").to_string(),
        "metadata" => crate::i18n::t("正在写入元数据与 Markdown").to_string(),
        "verifying" => crate::i18n::t("正在生成校验清单").to_string(),
        "packaging" => crate::i18n::t("正在打包 ZIP").to_string(),
        "done" => crate::i18n::t("已完成").to_string(),
        other => other.to_string(),
    }
}

fn display_path(path: &std::path::Path, mode: MigrationMode, source: MigrationSource) -> String {
    let text = path.display().to_string();
    if mode == MigrationMode::Import && source == MigrationSource::Eagle {
        if let Some(stripped) = text.strip_suffix(".library") {
            return stripped.to_string();
        }
    }
    text
}

fn format_elapsed(ms: u64) -> String {
    if ms < 1000 {
        crate::i18n::tf("{} 毫秒", &[("0", ms.to_string())])
    } else {
        format!("{:.1} {}", ms as f64 / 1000.0, crate::i18n::t("秒"))
    }
}

impl AppView {
    pub(super) fn render_migration_body(
        &mut self,
        style: &MigrationStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let (mode, source, stage, scan, progress, result, error, issues_expanded) = {
            let st = &self.migration;
            (
                st.mode,
                st.source,
                st.stage,
                st.scan.clone(),
                st.progress.clone(),
                st.result.clone(),
                st.error.clone(),
                st.issues_expanded,
            )
        };
        let focused = self.migration.focused_action();
        let busy = self.migration.scanning || self.migration.running;
        let cancel_requested = self.migration.cancel_requested;
        let preserve_folders = self.migration.preserve_folders;
        let skip_duplicates = self.migration.skip_duplicates;
        let markdown = self.migration.markdown;
        let redact = self.migration.redact;
        let zip = self.migration.zip;
        let path = self.migration.current_path().cloned();
        let style = style;
        // ---- 主体 ----
        let mut body = v_flex().w_full().min_w(px(0.)).gap(px(12.));

        if stage != MigrationStage::Done {
            if mode == MigrationMode::Import {
                let ribbon = self.render_migration_source_ribbon(&style, cx);
                let source_focused = matches!(
                    focused,
                    Some(MigrationAction::SourceFolder | MigrationAction::SourceEagle)
                );
                let ribbon_wrap = div()
                    .p(px(2.))
                    .rounded(px(12.))
                    .when(source_focused, |d| d.bg(style.selected))
                    .child(ribbon);
                body = body.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(style.text)
                                        .child(crate::i18n::t("来源")),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(relative(1.35))
                                        .text_color(style.text3)
                                        .child(if source == MigrationSource::Eagle {
                                            crate::i18n::t("保留文件夹树、标签、备注、链接与评分")
                                        } else {
                                            crate::i18n::t("保留多层目录结构并自动去重")
                                        }),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(8.))
                                .child(ribbon_wrap)
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(style.text2)
                                        .child(crate::i18n::t(source.label())),
                                ),
                        ),
                );
            }

            // 路径选择卡
            let pick_hover = self.hover_value("mig:pick");
            let (placeholder, hint) = match (mode, source) {
                (MigrationMode::Import, MigrationSource::Folder) => (
                    crate::i18n::t("选择文件夹…"),
                    crate::i18n::t("只读扫描，原文件不会被修改或移动"),
                ),
                (MigrationMode::Import, MigrationSource::Eagle) => (
                    crate::i18n::t("选择 Eagle 图库…"),
                    crate::i18n::t("只读打开 Eagle 图库，绝不写入原图库"),
                ),
                (MigrationMode::Export, _) => (
                    crate::i18n::t("选择导出位置…"),
                    crate::i18n::t("只读导出不锁库；目标非空时自动新建子目录"),
                ),
            };
            let path_label = path
                .as_ref()
                .map(|p| display_path(p, mode, source))
                .unwrap_or_else(|| placeholder.to_string());
            let path_selected = path.is_some();
            let pick_focused = focused == Some(MigrationAction::PickPath) && !busy;
            let pick_bg = if pick_focused {
                style.selected
            } else if pick_hover > 0.01 {
                mix(style.card_bg, style.track, pick_hover.clamp(0., 1.))
            } else {
                style.card_bg
            };
            let path_icon: AnyElement = match (mode, source) {
                (MigrationMode::Import, MigrationSource::Eagle) => {
                    eagle_icon(15., style.eagle_brand).into_any_element()
                }
                _ => icon_el(IconName::FolderOpen, 15., style.text2).into_any_element(),
            };
            let picker = h_flex()
                .id("mig:pick")
                .relative()
                .w_full()
                .min_h(px(52.))
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(RADIUS_CARD))
                .bg(pick_bg)
                .when(!busy, |d| d.cursor_pointer())
                .when(!busy, |d| {
                    d.on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("mig:pick", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.run_migration_action(MigrationAction::PickPath, window, cx);
                    }))
                });
            body = body.child(picker.child(
                div()
                    .flex_shrink_0()
                    .w(px(32.))
                    .h(px(32.))
                    .rounded(px(9.))
                    .bg(style.track)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(path_icon),
            ).child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if path_selected { style.text } else { style.text2 })
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(path_label),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(style.text3)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(hint),
                    ),
            ).child(icon_el(IconName::ChevronRight, 13., style.text3)));

            if let Some(err) = &error {
                body = body.child(notice_box(&style, style.danger, err.clone()));
            }

            if stage == MigrationStage::Scanning {
                body = body.child(
                    card_surface(&style)
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(style.text)
                                .child(crate::i18n::t("正在预检文件、重复项与目标磁盘空间…")),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(style.text3)
                                .child(crate::i18n::t("预检只读，不会改动任何文件。")),
                        ),
                );
            } else if stage == MigrationStage::Running {
                let p = progress.unwrap_or_default();
                let frac = if p.total > 0 {
                    p.done as f32 / p.total as f32
                } else {
                    0.0
                };
                let mut card = card_surface(&style)
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(style.text)
                                    .child(if cancel_requested {
                                        crate::i18n::t("正在取消，已完成的条目会保留…").to_string()
                                    } else {
                                        phase_label(&p.phase)
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .text_color(style.text2)
                                    .child(if p.total > 0 {
                                        format!("{}/{}", p.done.min(p.total), p.total)
                                    } else {
                                        crate::i18n::t("处理中").to_string()
                                    }),
                            ),
                    )
                    .child(progress_bar(&style, frac));
                if !p.current.is_empty() {
                    card = card.child(
                        div()
                            .text_size(px(11.))
                            .text_color(style.text3)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(p.current.clone()),
                    );
                }
                let stats_line = match mode {
                    MigrationMode::Import => crate::i18n::tf(
                        "已导入 {} · 跳过重复 {} · 失败 {}",
                        &[
                            ("0", p.imported.to_string()),
                            ("1", p.skipped_duplicates.to_string()),
                            ("2", p.failed.to_string()),
                        ],
                    ),
                    MigrationMode::Export => crate::i18n::tf(
                        "已处理 {} 项",
                        &[("0", p.done.to_string())],
                    ),
                };
                body = body.child(card.child(
                    div()
                        .text_size(px(11.))
                        .text_color(style.text2)
                        .child(stats_line),
                ));
            } else {
                // Setup / Ready：选项 + 预检摘要
                let mut options = card_surface(&style).gap(px(2.));
                match mode {
                    MigrationMode::Import => {
                        options = options
                            .child(
                                self.mig_toggle(
                                    &style,
                                    MigrationAction::TogglePreserveFolders,
                                    "mig:opt:folders",
                                    crate::i18n::t("保留文件夹结构"),
                                    crate::i18n::t("按源目录相对路径还原多层文件夹"),
                                    preserve_folders,
                                    focused == Some(MigrationAction::TogglePreserveFolders),
                                    cx,
                                ),
                            )
                            .child(
                                self.mig_toggle(
                                    &style,
                                    MigrationAction::ToggleSkipDuplicates,
                                    "mig:opt:dup",
                                    crate::i18n::t("自动跳过重复素材"),
                                    crate::i18n::t("按内容 SHA-256 去重，重复项不重复复制"),
                                    skip_duplicates,
                                    focused == Some(MigrationAction::ToggleSkipDuplicates),
                                    cx,
                                ),
                            );
                    }
                    MigrationMode::Export => {
                        options = options
                            .child(
                                self.mig_toggle(
                                    &style,
                                    MigrationAction::ToggleMarkdown,
                                    "mig:opt:md",
                                    crate::i18n::t("生成可读 Markdown 层"),
                                    crate::i18n::t("正文、备注、高亮与标注，图片使用相对链接"),
                                    markdown,
                                    focused == Some(MigrationAction::ToggleMarkdown),
                                    cx,
                                ),
                            )
                            .child(
                                self.mig_toggle(
                                    &style,
                                    MigrationAction::ToggleRedact,
                                    "mig:opt:redact",
                                    crate::i18n::t("脱敏本机路径"),
                                    crate::i18n::t("剔除 item.json 中的本机绝对来源路径"),
                                    redact,
                                    focused == Some(MigrationAction::ToggleRedact),
                                    cx,
                                ),
                            )
                            .child(
                                self.mig_toggle(
                                    &style,
                                    MigrationAction::ToggleZip,
                                    "mig:opt:zip",
                                    crate::i18n::t("同时打包 ZIP"),
                                    crate::i18n::t("在导出目录旁生成同名 ZIP 压缩包"),
                                    zip,
                                    focused == Some(MigrationAction::ToggleZip),
                                    cx,
                                ),
                            );
                    }
                }
                body = body.child(options);

                if let Some(scan) = &scan {
                    let mut summary = card_surface(&style).gap(px(2.)).child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .pb(px(4.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(style.text)
                                    .child(crate::i18n::t("预检结果")),
                            )
                            .when(scan.library_name.is_some(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(style.text2)
                                        .child(scan.library_name.clone().unwrap_or_default()),
                                )
                            }),
                    );
                    match mode {
                        MigrationMode::Import => {
                            summary = summary
                                .child(kv_row(
                                    &style,
                                    crate::i18n::t("待导入素材"),
                                    crate::i18n::tf("{} 项", &[("0", scan.media_files.to_string())]),
                                ))
                                .child(kv_row(
                                    &style,
                                    crate::i18n::t("预计体积"),
                                    crate::video_intake::bytes_label(scan.total_bytes),
                                ));
                            if scan.estimated_duplicates > 0 {
                                summary = summary.child(kv_row(
                                    &style,
                                    crate::i18n::t("重复预估"),
                                    crate::i18n::tf(
                                        "{} 项",
                                        &[("0", scan.estimated_duplicates.to_string())],
                                    ),
                                ));
                            }
                            let skipped = scan.skipped_files + scan.skipped_deleted;
                            if skipped > 0 {
                                summary = summary.child(kv_row(
                                    &style,
                                    crate::i18n::t("将温和跳过"),
                                    crate::i18n::tf("{} 项", &[("0", skipped.to_string())]),
                                ));
                            }
                        }
                        MigrationMode::Export => {
                            summary = summary
                                .child(kv_row(
                                    &style,
                                    crate::i18n::t("活跃条目"),
                                    crate::i18n::tf("{} 项", &[("0", scan.media_files.to_string())]),
                                ))
                                .child(kv_row(
                                    &style,
                                    crate::i18n::t("预计文件"),
                                    crate::i18n::tf(
                                        "{} 个",
                                        &[("0", scan.estimated_files.to_string())],
                                    ),
                                ))
                                .child(kv_row(
                                    &style,
                                    crate::i18n::t("预计体积"),
                                    crate::video_intake::bytes_label(scan.total_bytes),
                                ));
                        }
                    }
                    if let Some(free) = scan.free_bytes {
                        summary = summary.child(kv_row(
                            &style,
                            crate::i18n::t("目标磁盘可用"),
                            crate::video_intake::bytes_label(free),
                        ));
                    }
                    body = body.child(summary);
                    if scan.insufficient_space {
                        let need = crate::video_intake::bytes_label(scan.required_bytes);
                        let free = scan
                            .free_bytes
                            .map(crate::video_intake::bytes_label)
                            .unwrap_or_else(|| crate::i18n::t("未知").to_string());
                        body = body.child(notice_box(
                            &style,
                            style.danger,
                            crate::i18n::tf(
                                "目标磁盘空间不足：需要 {need}，可用 {free}。请清理空间后再开始。",
                                &[("need", need), ("free", free)],
                            ),
                        ));
                    } else if !scan.issues.is_empty() {
                        let mut issue_card = card_surface(&style).gap(px(3.)).child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(style.text2)
                                .child(crate::i18n::tf(
                                    "有 {} 项会被温和跳过：",
                                    &[("0", scan.issues.len().to_string())],
                                )),
                        );
                        for issue in scan.issues.iter().take(2) {
                            issue_card = issue_card.child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(relative(1.35))
                                    .text_color(style.text3)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(format!("{}：{}", issue.name, issue.reason)),
                            );
                        }
                        if scan.issues.len() > 2 {
                            issue_card = issue_card.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(style.text3)
                                    .child(crate::i18n::tf(
                                        "其余 {} 项将在完成后保留明细",
                                        &[("0", (scan.issues.len() - 2).to_string())],
                                    )),
                            );
                        }
                        body = body.child(issue_card);
                    }
                }
            }
        } else if let Some(res) = &result {
            let title = if res.canceled {
                crate::i18n::t("已取消").to_string()
            } else {
                match mode {
                    MigrationMode::Import => crate::i18n::t("导入完成").to_string(),
                    MigrationMode::Export => crate::i18n::t("导出完成").to_string(),
                }
            };
            let mut card = card_surface(&style).gap(px(3.)).child(
                div()
                    .pb(px(4.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(style.text)
                    .child(title),
            );
            if res.canceled {
                let note = match mode {
                    MigrationMode::Import => crate::i18n::tf(
                        "已导入的 {} 项会保留，未整批回滚。",
                        &[("0", res.imported.to_string())],
                    ),
                    MigrationMode::Export => {
                        crate::i18n::t("临时产物已清理，未留下半成品。").to_string()
                    }
                };
                card = card.child(
                    div()
                        .pb(px(2.))
                        .text_size(px(11.5))
                        .text_color(style.text2)
                        .child(note),
                );
            }
            match mode {
                MigrationMode::Import => {
                    card = card
                        .child(kv_row(
                            &style,
                            crate::i18n::t("成功导入"),
                            crate::i18n::tf("{} 项", &[("0", res.imported.to_string())]),
                        ))
                        .child(kv_row(
                            &style,
                            crate::i18n::t("跳过重复"),
                            crate::i18n::tf("{} 项", &[("0", res.skipped_duplicates.to_string())]),
                        ));
                    if res.skipped_unsupported > 0 {
                        card = card.child(kv_row(
                            &style,
                            crate::i18n::t("温和跳过"),
                            crate::i18n::tf(
                                "{} 项",
                                &[("0", res.skipped_unsupported.to_string())],
                            ),
                        ));
                    }
                    if res.failed > 0 {
                        card = card.child(kv_row(
                            &style,
                            crate::i18n::t("失败"),
                            crate::i18n::tf("{} 项", &[("0", res.failed.to_string())]),
                        ));
                    }
                    if res.skipped_deleted > 0 {
                        card = card.child(kv_row(
                            &style,
                            crate::i18n::t("跳过 Eagle 回收站"),
                            crate::i18n::tf("{} 项", &[("0", res.skipped_deleted.to_string())]),
                        ));
                    }
                    if res.folders_created > 0 {
                        card = card.child(kv_row(
                            &style,
                            crate::i18n::t("新建文件夹"),
                            crate::i18n::tf("{} 个", &[("0", res.folders_created.to_string())]),
                        ));
                    }
                }
                MigrationMode::Export => {
                    card = card
                        .child(kv_row(
                            &style,
                            crate::i18n::t("导出条目"),
                            crate::i18n::tf("{} 项", &[("0", res.imported.to_string())]),
                        ))
                        .child(kv_row(
                            &style,
                            crate::i18n::t("导出文件"),
                            crate::i18n::tf("{} 个", &[("0", res.files.to_string())]),
                        ))
                        .child(kv_row(
                            &style,
                            crate::i18n::t("导出体积"),
                            crate::video_intake::bytes_label(res.bytes),
                        ));
                    if markdown {
                        card = card.child(kv_row(
                            &style,
                            crate::i18n::t("Markdown 文件"),
                            crate::i18n::tf("{} 个", &[("0", res.markdown_files.to_string())]),
                        ));
                    }
                    if res.checksums_written {
                        card = card.child(kv_row(
                            &style,
                            crate::i18n::t("校验清单"),
                            "checksums.sha256",
                        ));
                    }
                    if res.zip_path.is_some() {
                        card = card.child(kv_row(
                            &style,
                            crate::i18n::t("ZIP 压缩包"),
                            crate::i18n::t("已生成"),
                        ));
                    }
                }
            }
            card = card.child(kv_row(
                &style,
                crate::i18n::t("耗时"),
                format_elapsed(res.elapsed_ms),
            ));
            if !res.result_dir.as_os_str().is_empty() {
                card = card.child(
                    v_flex()
                        .w_full()
                        .gap(px(2.))
                        .pt(px(4.))
                        .child(section_label(&style, crate::i18n::t("结果目录")))
                        .child(
                            div()
                                .w_full()
                                .text_size(px(11.5))
                                .text_color(style.text2)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(res.result_dir.display().to_string()),
                        ),
                );
            }
            body = body.child(card);

            if let Some(err) = &error {
                body = body.child(notice_box(&style, style.danger, err.clone()));
            }

            if !res.issues.is_empty() {
                let toggle_label = if issues_expanded {
                    crate::i18n::tf("收起明细（{} 项）", &[("0", res.issues.len().to_string())])
                } else {
                    crate::i18n::tf("查看明细（{} 项）", &[("0", res.issues.len().to_string())])
                };
                let toggle_focused = focused == Some(MigrationAction::ToggleIssues);
                body = body.child(
                    h_flex()
                        .w_full()
                        .justify_start()
                        .child(self.mig_secondary_action(
                            &style,
                            MigrationAction::ToggleIssues,
                            "mig:issues",
                            toggle_label,
                            true,
                            toggle_focused,
                            cx,
                        )),
                );
                if issues_expanded {
                    let mut list = card_surface(&style).gap(px(3.));
                    for issue in &res.issues {
                        list = list.child(
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(style.text)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(issue.name.clone()),
                                )
                                .child(
                                    div()
                                        .max_w(relative(0.55))
                                        .text_size(px(11.))
                                        .text_color(style.text3)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(issue.reason.clone()),
                                ),
                        );
                    }
                    body = body.child(
                        div()
                            .id("mig:issue-list")
                            .w_full()
                            .max_h(px(132.))
                            .overflow_y_scrollbar()
                            .child(list),
                    );
                }
            }
        }

        body
    }
}
