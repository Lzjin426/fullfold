//! 「设置 → 图库迁移与导出」分区：当前资料库摘要 + 导入 / 导出入口（与弹窗共用同一状态机）。

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::bg::Job;
use crate::state::migration::{MigrationMode, MigrationSource};
use crate::ui::migration::style::MigrationStyle;
use crate::ui::settings_modal::{
    SECTION_GAP, SettingsStyle, button_shell, muted_note, section, setting_row, small_button,
};
use crate::ui::settings_modal::SettingsButtonKind;

impl AppView {
    pub(crate) fn render_settings_migration(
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

        let mut lib_rows = vec![setting_row(
            &s,
            lib_name,
            Some(lib_root_display),
            {
                let key = "set:mig:open-lib";
                let hover = self.hover_value(key);
                let root = lib_root.clone();
                button_shell(
                    &s,
                    key,
                    SettingsButtonKind::Secondary,
                    hover,
                    root.is_some(),
                )
                .child(crate::i18n::t("打开位置"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:mig:open-lib", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .when_some(root, |d, root| {
                    d.on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                        #[cfg(not(target_family = "wasm"))]
                        this.bg.send(Job::OpenPath(root.clone()));
                        #[cfg(target_family = "wasm")]
                        let _ = &root;
                    }))
                })
            },
        )];
        if let Some((_state, text)) = self.migration_activity_line() {
            lib_rows.push(setting_row(
                &s,
                crate::i18n::t("最近任务"),
                Some(text),
                {
                    let key = "set:mig:continue";
                    let hover = self.hover_value(key);
                    button_shell(&s, key, SettingsButtonKind::Secondary, hover, true)
                        .child(crate::i18n::t("打开"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:mig:continue", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_migration_modal(this.migration.mode, window, cx);
                        }))
                },
            ));
        }
        let lib_section = section(crate::i18n::t("当前资料库"), &s, lib_rows);

        let source = self.migration.source;
        let mig_style = MigrationStyle::for_palette(&p);
        let import_ribbon = self.render_migration_source_ribbon(&mig_style, cx);
        let source_control = h_flex()
            .items_center()
            .gap(px(8.))
            .child(import_ribbon)
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(mig_style.text2)
                    .child(crate::i18n::t(source.label())),
            );
        let source_row = setting_row(
            &s,
            crate::i18n::t("导入来源"),
            Some(crate::i18n::t("文件夹保留多层结构；Eagle 保留标签、备注、链接与评分").to_string()),
            source_control,
        );
        let (import_title, import_desc, import_btn_label, import_btn_key) = match source {
            MigrationSource::Folder => (
                crate::i18n::t("从多层文件夹导入"),
                crate::i18n::t(
                    "还原多层目录结构 · 流式复制并计算 SHA-256 · 自动去重 · 原文件只读",
                ),
                crate::i18n::t("导入…"),
                "set:mig:import-folder",
            ),
            MigrationSource::Eagle => (
                crate::i18n::t("从 Eagle 导入"),
                crate::i18n::t(
                    "保留文件夹树、标签、备注、来源链接与评分 · 默认跳过回收站 · 原图库只读",
                ),
                crate::i18n::t("导入…"),
                "set:mig:import-eagle",
            ),
        };
        let import_btn = {
            let key = import_btn_key;
            let hover = self.hover_value(key);
            small_button(&s, key, import_btn_label, hover)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_migration_modal(MigrationMode::Import, window, cx);
                    cx.notify();
                }))
        };
        let import_section = section(
            crate::i18n::t("导入素材"),
            &s,
            vec![
                source_row,
                setting_row(
                    &s,
                    import_title,
                    Some(import_desc.to_string()),
                    import_btn,
                ),
            ],
        );

        let export_btn = {
            let key = "set:mig:export";
            let hover = self.hover_value(key);
            small_button(&s, key, crate::i18n::t("导出…"), hover)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_migration_modal(MigrationMode::Export, window, cx);
                    cx.notify();
                }))
        };
        let export_section = section(
            crate::i18n::t("导出整库"),
            &s,
            vec![setting_row(
                &s,
                crate::i18n::t("整库无锁定导出"),
                Some(crate::i18n::t(
                    "原始文件 + 可选 Markdown + manifest.json + checksums.sha256，目标可选 ZIP",
                ).to_string()),
                export_btn,
            )],
        );

        let promise = muted_note(
            &s,
            crate::i18n::t(
                "导出包绝不包含 .fullfold、索引、缓存、暂存或本机令牌；默认剔除本机绝对来源路径。导入与导出全程只读源目录，不修改原文件。",
            ),
        );

        v_flex()
            .gap(px(SECTION_GAP))
            .child(lib_section)
            .child(import_section)
            .child(export_section)
            .child(promise)
    }

    /// 设置页「最近任务」一行摘要：仅展示可读状态，不暴露本机绝对路径。
    fn migration_activity_line(&self) -> Option<(MigrationMode, String)> {
        let st = &self.migration;
        let mode = st.mode;
        if st.scanning {
            return Some((mode, crate::i18n::t("正在预检…").to_string()));
        }
        if st.running {
            return Some((mode, crate::i18n::t("正在处理…").to_string()));
        }
        if let Some(res) = &st.result {
            if res.canceled {
                return Some((mode, crate::i18n::t("上次任务已取消").to_string()));
            }
            return Some((
                mode,
                crate::i18n::tf("上次完成 {} 项", &[("0", res.imported.to_string())]),
            ));
        }
        if st.scan.is_some() {
            return Some((mode, crate::i18n::t("预检已完成，等待开始").to_string()));
        }
        None
    }
}
