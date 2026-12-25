//! 阅读「··· 更多」菜单：按 V9 参考图分组（搜索 / 导出与复制 / 来源 / 归类 / 危险置底），
//! 保留全部既有功能入口；通用剪藏版本历史不在本批范围，已关联 Quiet 的版本历史条件保留。

use super::*;

impl AppView {
    pub(super) fn fill_reader_more_menu(
        &mut self,
        menu: &mut crate::ui::menu::MenuPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;

        // 块 1：搜索（全局搜索 + 页内查找）。
        menu.block();
        {
            let key = "pop:reader:global-search";
            let shortcut = crate::ui::shortcuts::command_combo_label("search.panel");
            let row = menu_item(
                key,
                IconName::Search,
                crate::i18n::t("全局搜索"),
                Some(shortcut.as_str()),
                false,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_popup();
                this.open_search_panel(window, cx);
            }));
            menu.push(row, menu_metrics::ROW_H);
        }
        {
            let key = "pop:reader:find";
            let shortcut = crate::ui::shortcuts::command_combo_label("search.find");
            let row = menu_item(
                key,
                IconName::TextSearch,
                crate::i18n::t("页内查找"),
                Some(shortcut.as_str()),
                false,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_popup();
                this.open_reader_find(window, cx);
            }));
            menu.push(row, menu_metrics::ROW_H);
        }
        {
            let key = "pop:reader:popout";
            let id = self.clip_reader.as_ref().map(|c| c.id.clone());
            let row = menu_item(
                key,
                IconName::AppWindow,
                crate::i18n::t("在独立窗口中打开"),
                None,
                false,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.close_popup();
                if let Some(id) = id.clone() {
                    let anchor = crate::ui::compare_window::window_center_global(window);
                    this.open_reader_popout(&id, Some(anchor), cx);
                }
                cx.notify();
            }));
            menu.push(row, menu_metrics::ROW_H);
        }

        // 块 2：导出与复制。旧 Quiet / Obsidian / 自选文件夹三个直导入整合并进「导出…」
        // 弹窗（弹窗头部可切换三目标，已关联 Quiet 的状态卡与版本历史入口仍在）。
        menu.block();
        {
            let key = "pop:reader:copy-ai";
            let shortcut = crate::ui::shortcuts::command_combo_label("item.copy_ai");
            let row = menu_item(
                key,
                IconName::Sparkles,
                crate::i18n::t("复制给 Agent"),
                Some(shortcut.as_str()),
                false,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_popup();
                this.copy_ai_clip(cx);
            }));
            menu.push(row, menu_metrics::ROW_H);
        }
        {
            let key = "pop:reader:export";
            let id = self.clip_reader.as_ref().map(|c| c.id.clone());
            let target = self
                .settings
                .export_target
                .as_deref()
                .and_then(crate::ui::quiet_modal::ExportTarget::from_str)
                .unwrap_or(crate::ui::quiet_modal::ExportTarget::Quiet);
            let row = menu_item(
                key,
                IconName::Share2,
                crate::i18n::t("导出…"),
                None,
                false,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.close_popup();
                if let Some(id) = id.clone() {
                    this.open_export_dialog(vec![id], target, window, cx);
                }
                cx.notify();
            }));
            menu.push(row, menu_metrics::ROW_H);
        }
        for entry in reader_more_entries(false, false) {
            let (key, icon, label) = match entry {
                ReaderMoreEntry::CopyMarkdown => (
                    "pop:reader:copy-md",
                    IconName::Copy,
                    crate::i18n::t("复制 Markdown"),
                ),
                ReaderMoreEntry::CopyHtml => (
                    "pop:reader:copy-html",
                    IconName::ClipboardPaste,
                    crate::i18n::t("复制 HTML"),
                ),
                _ => continue,
            };
            let row = menu_item(
                key,
                icon,
                label,
                None,
                false,
                &p,
                self.hover_value(key),
                cx,
            );
            let row = match entry {
                ReaderMoreEntry::CopyMarkdown => row.on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.close_popup();
                        this.clip_reader_copy_markdown(cx);
                    },
                )),
                ReaderMoreEntry::CopyHtml => row.on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.close_popup();
                        this.clip_reader_copy_html(cx);
                    },
                )),
                _ => row,
            };
            menu.push(row, menu_metrics::ROW_H);
        }
        // 复制全部标注：旧标注面板子顶条已移除，能力统一收进「··· 更多」菜单。
        {
            let (is_article, has_highlights) = self
                .clip_reader
                .as_ref()
                .and_then(|c| c.item.as_ref())
                .map(|it| (it.kind == ItemKind::Article, !it.highlights.is_empty()))
                .unwrap_or((false, false));
            if reader_more_copy_highlights_visible(is_article, has_highlights) {
                let key = "pop:reader:copy-highlights";
                let row = menu_item(
                    key,
                    IconName::Highlighter,
                    crate::i18n::t("复制全部标注"),
                    None,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_popup();
                    this.copy_all_highlights_md(cx);
                }));
                menu.push(row, menu_metrics::ROW_H);
            }
        }
        // 既有 Quiet 双向同步版本历史：只在已关联且功能开启时显示，不新增通用版本历史。
        let linked = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .and_then(|item| item.quiet_doc.clone());
        let plan = quiet_more_plan(
            crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED,
            linked.is_some(),
            self.quiet_integration.quiet_cli_missing,
        );
        if plan.show_versions {
            if let Some(id) = self.clip_reader.as_ref().map(|c| c.id.clone()) {
                let key = "pop:share:quiet-versions";
                let row = menu_item(
                    key,
                    IconName::FileClock,
                    crate::i18n::t("Quiet 版本历史"),
                    None,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.close_popup();
                    this.open_quiet_versions(id.clone(), window, cx);
                    cx.notify();
                }));
                menu.push(row, menu_metrics::ROW_H);
            }
        }

        // 块 3：来源（在浏览器打开原网页 / 打开离线网页快照）。
        let snapshot = self.clip_reader.as_ref().and_then(|c| c.snapshot.clone());
        let origin_url = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .and_then(|item| item.source_url.clone());
        let origin_shortcut = crate::ui::shortcuts::command_combo_label("reader.open_source");
        let source_entries: Vec<ReaderMoreEntry> =
            reader_more_entries(origin_url.is_some(), snapshot.is_some())
                .into_iter()
                .filter(|entry| {
                    matches!(entry, ReaderMoreEntry::OpenOrigin | ReaderMoreEntry::Snapshot)
                })
                .collect();
        if !source_entries.is_empty() {
            menu.block();
            if let Some(url) = origin_url.clone() {
                let key = "pop:reader:recapture";
                let row = menu_item(
                    key,
                    IconName::RefreshCw,
                    "重新抓取",
                    None,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.close_popup();
                    this.bg.send(Job::OpenUrl(url.clone()));
                    this.show_notice(
                        "已打开原网页，在浏览器点 Fullfold 插件剪藏后会比对变化并询问覆盖或新建"
                            .to_string(),
                    );
                    cx.notify();
                }));
                menu.push(row, menu_metrics::ROW_H);
            }
            for entry in source_entries {
                let (key, icon, label, shortcut) = match entry {
                    ReaderMoreEntry::OpenOrigin => (
                        "pop:reader:origin",
                        IconName::ExternalLink,
                        crate::i18n::t("在浏览器打开原网页"),
                        Some(origin_shortcut.as_str()),
                    ),
                    ReaderMoreEntry::Snapshot => (
                        "pop:reader:snapshot",
                        IconName::Globe,
                        crate::i18n::t("打开离线网页快照"),
                        None,
                    ),
                    _ => continue,
                };
                let row = menu_item(
                    key,
                    icon,
                    label,
                    shortcut,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                );
                let row = match entry {
                    ReaderMoreEntry::OpenOrigin => {
                        let Some(url) = origin_url.clone() else {
                            continue;
                        };
                        row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_popup();
                            this.bg.send(Job::OpenUrl(url.clone()));
                            cx.notify();
                        }))
                    }
                    ReaderMoreEntry::Snapshot => {
                        let Some(path) = snapshot.clone() else {
                            continue;
                        };
                        row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_popup();
                            this.bg.send(Job::OpenPath(path.clone()));
                            this.show_notice(crate::i18n::t("已在浏览器打开离线快照").into());
                            cx.notify();
                        }))
                    }
                    _ => row,
                };
                menu.push(row, menu_metrics::ROW_H);
            }
        }

        // 块 4：归入文件夹…（打开右侧信息栏的单选文件夹下拉；与下拉/拖拽同一规则）。
        menu.block();
        {
            let key = "pop:reader:folder";
            let row = menu_item(
                key,
                IconName::FolderInput,
                crate::i18n::t("归入文件夹…"),
                None,
                false,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_popup();
                this.open_picker_for_selection(false, window, cx);
            }));
            menu.push(row, menu_metrics::ROW_H);
        }

        // 块 5：危险操作置底（移入回收站 / 恢复剪藏）。
        if let Some((id, is_trashed)) = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref().map(|it| (it.id.clone(), it.deleted_at.is_some())))
        {
            menu.block();
            let key = "pop:reader:trash";
            let row = menu_item(
                key,
                if is_trashed { IconName::ArrowLeft } else { IconName::Trash },
                if is_trashed {
                    crate::i18n::t("恢复剪藏")
                } else {
                    crate::i18n::t("移入回收站")
                },
                None,
                !is_trashed,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_popup();
                if is_trashed {
                    this.restore_items(vec![id.clone()], cx);
                } else {
                    this.trash_items(vec![id.clone()], cx);
                }
                cx.notify();
            }));
            menu.push(row, menu_metrics::ROW_H);
        }
    }
}
