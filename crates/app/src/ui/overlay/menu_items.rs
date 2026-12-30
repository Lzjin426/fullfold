//! Overlay menu_items.

use super::*;
use crate::ContextMenu;

impl AppView {
    /// 统计选中集合里各类型条目的数量（只算当前视图能匹配到的条目）。
    pub(super) fn selection_summary(&self, ids: &[crate::api::ItemId]) -> SelectionSummary {
        let mut sel = SelectionSummary {
            total: ids.len(),
            ..Default::default()
        };
        for it in self.collection.items.iter() {
            if !ids.iter().any(|id| id == &it.id) {
                continue;
            }
            match it.kind {
                ItemKind::Image => sel.images += 1,
                ItemKind::Article => sel.articles += 1,
                ItemKind::Video => sel.videos += 1,
            }
        }
        sel
    }

    /// 条目右键菜单：顺序与分栏由 `item_menu_plan` 决定，这里只负责换成图标与点击行为。
    pub(super) fn build_item_context_menu(
        &mut self,
        panel: &mut MenuPanel,
        primary_id: crate::api::ItemId,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let sel_ids = if self.collection.selection.is_empty() {
            vec![primary_id.clone()]
        } else {
            self.collection.selection.clone()
        };
        let n = sel_ids.len();
        let in_trash = self.navigation.nav == NavSel::Trash;
        let primary = self.collection.items.iter().find(|i| i.id == primary_id).cloned();
        let primary_kind = primary.as_ref().map(|i| i.kind);
        // 网址只对单选且非空时可用，跳转与复制链接两个入口共用同一份来源。
        let primary_url = copyable_source_url(
            n,
            primary.as_ref().and_then(|i| i.source_url.as_deref()),
        );
        let sel = self.selection_summary(&sel_ids);
        let primary_video_ready = primary
            .as_ref()
            .is_some_and(|item| item.video_ready);
        // 归档/取消归档文案与 E 快捷键同源：依据当前选中项已知状态判断。
        let mut known: Vec<(crate::api::ItemId, crate::api::ItemStatus)> = self
            .collection
            .sel_items
            .iter()
            .map(|i| (i.id.clone(), i.status))
            .collect();
        if let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.as_ref()) {
            known.push((item.id.clone(), item.status));
        }
        if let Some((id, item, _)) = self.collection.sel_item.as_ref() {
            known.push((id.clone(), item.status));
        }
        let all_archived = crate::selection_all_archived(
            &sel_ids,
            &known,
            self.navigation.nav == NavSel::Archived,
        );
        let mut plan = item_menu_plan(
            &sel,
            primary_kind,
            primary_url.as_deref(),
            primary_video_ready,
            in_trash,
            !self.collection.folders.is_empty(),
            all_archived,
        );
        if n == 1 && !in_trash && primary.as_ref().is_some_and(|item| item.kind == ItemKind::Article && item.platform.is_some()) {
            let mut video_actions = vec![MenuEntry::DownloadVideo];
            if primary_video_ready {
                video_actions.push(MenuEntry::OpenSystemPlayer);
                video_actions.push(MenuEntry::TrimVideoFile);
            }
            plan.insert(1, video_actions);
        } else if n == 1 && !in_trash && primary_kind == Some(ItemKind::Video) && primary_video_ready {
            if let Some(last) = plan.last_mut() {
                last.insert(0, MenuEntry::TrimVideoFile);
            }
        }

        for block in plan {
            panel.block();
            for entry in block {
                match entry {
                    MenuEntry::Open(kind) => {
                        let pid = primary_id.clone();
                        let icon = match kind {
                            ItemKind::Article => IconName::BookOpen,
                            ItemKind::Image | ItemKind::Video => IconName::Eye,
                        };
                        let key = "ctx:preview";
                        let shortcut = "Space";
                        let item = menu_item(
                            key,
                            icon,
                            open_label(kind),
                            Some(shortcut),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            if let Some(ix) = this.collection.items.iter().position(|i| i.id == pid) {
                                if kind == ItemKind::Image
                                    && this.space == AppSpace::Gallery
                                    && this.modal.overlay.is_none()
                                {
                                    this.open_quicklook_from_gallery(ix, window, cx);
                                } else {
                                    this.open_any(ix, window, cx);
                                }
                            }
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenDetail => {
                        let pid = primary_id.clone();
                        let key = "ctx:detail";
                        let item = menu_item(
                            key,
                            IconName::ImageUpscale,
                            crate::i18n::t("打开详情"),
                            Some("↵"),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            if let Some(ix) = this.collection.items.iter().position(|i| i.id == pid) {
                                this.open_any(ix, window, cx);
                            }
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::EditTags => {
                        let key = "ctx:tags";
                        let item = menu_item(
                            key,
                            IconName::Tag,
                            crate::i18n::t("编辑标签"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            let pos = ev.position();
                            let batch = this.collection.selection.len() > 1;
                            this.open_tag_popover(
                                batch,
                                false,
                                None,
                                (pos.x.into(), pos.y.into()),
                                window,
                                cx,
                            );
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::More => {
                        let pid = primary_id.clone();
                        let key = "ctx:more";
                        let item = menu_item(
                            key,
                            IconName::Ellipsis,
                            crate::i18n::t("更多"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let pos = this
                                .navigation
                                .context_menu
                                .as_ref()
                                .map(|m| point(m.pos.x + px(menu_metrics::WIDTH + 4.0), m.pos.y))
                                .unwrap_or_else(|| point(px(0.), px(0.)));
                            this.open_context_submenu(ContextMenu {
                                kind: ContextMenuKind::ItemMore(pid.clone()),
                                pos,
                            });
                            this.grid_focus.focus(window, cx);
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::RenameItem => {
                        let key = "ctx:rename";
                        let item = menu_item(
                            key,
                            IconName::Pencil,
                            crate::i18n::t("重命名"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            this.set_inspector_open(true);
                            this.begin_edit(crate::EditField::Title, window, cx);
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Archive(label) => {
                        let key = "ctx:archive";
                        let archive_hint = command_combo_label("item.archive");
                        let item = menu_item(
                            key,
                            IconName::Archive,
                            label,
                            Some(archive_hint.as_str()),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.archive_toggle_selection(cx);
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::CompareWindow => {
                        let pid = primary_id.clone();
                        let key = "ctx:compare";
                        let item = menu_item(
                            key,
                            IconName::PanelsTopLeft,
                            crate::i18n::t("独立对照窗"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            let anchor = crate::ui::compare_window::window_center_global(window);
                            this.open_compare_window_gallery(&pid, Some(anchor), cx);
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::PopoutReader => {
                        let pid = primary_id.clone();
                        let key = "ctx:reader-popout";
                        let item = menu_item(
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
                            this.close_context_menu();
                            let anchor = crate::ui::compare_window::window_center_global(window);
                            this.open_reader_popout(&pid, Some(anchor), cx);
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::DownloadVideo => {
                        let pid = primary_id.clone();
                        let key = "ctx:video-dl";
                        let label = if primary_video_ready {
                            crate::i18n::t("重新下载视频")
                        } else {
                            crate::i18n::t("离线下载")
                        };
                        let item = menu_item(
                            key,
                            IconName::Download,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.start_video_download_force(pid.clone(), true, cx);
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenSystemPlayer => {
                        let pid = primary_id.clone();
                        let key = "ctx:video-play";
                        let item = menu_item(
                            key,
                            IconName::Video,
                            crate::i18n::t("用系统播放器打开"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::OpenVideo(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::TrimVideoFile => {
                        let pid = primary_id.clone();
                        let (video_id, measured_bytes) = self.local_video_delete_summary(&pid);
                        let bytes = if measured_bytes > 0 {
                            measured_bytes
                        } else {
                            primary
                                .as_ref()
                                .map(|item| item.expected_bytes.unwrap_or(item.bytes))
                                .unwrap_or(0)
                        };
                        let title = primary.as_ref().map(|item| item.title.clone());
                        let key = "ctx:video-trim";
                        let trim_label = crate::i18n::t("删除本地视频（仅保留封面）");
                        panel.note_content_width(crate::ui::menu::menu_item_content_width(
                            trim_label,
                            None,
                        ));
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            trim_label,
                            None,
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            this.open_direct_video_delete_confirm(
                                pid.clone(),
                                video_id.clone(),
                                bytes,
                                title.clone(),
                                window,
                                cx,
                            );
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenUrl => {
                        if primary_url.is_none() {
                            continue;
                        }
                        let source_id = primary_id.clone();
                        let key = "ctx:open-url";
                        let item = menu_item(
                            key,
                            IconName::ExternalLink,
                            crate::i18n::t("跳回原网页"),
                            Some("O"),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::OpenItemSource(source_id.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::QuietExport(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:quiet";
                        let item = menu_item(
                            key,
                            IconName::Send,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.close_context_menu();
                                this.open_quiet_export_dialog(ids.clone(), window, cx);
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::ObsidianExport(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:obsidian";
                        let item = crate::ui::menu::menu_item_obsidian(
                            key,
                            label,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.close_context_menu();
                                this.open_obsidian_export_dialog(ids.clone(), window, cx);
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::MediaExport(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:export";
                        let item = menu_item(
                            key,
                            IconName::Share2,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            // 右键菜单可能与底栏、右栏同时存在。只认打开本菜单的指针，
                            // 不依赖其它入口是否渲染，菜单已收起时退到本次点击位置。
                            let pos = this.navigation.context_menu.as_ref()
                                .map(|menu| menu.pos)
                                .unwrap_or_else(|| ev.position());
                            this.close_context_menu();
                            let anchor = (pos.x.as_f32(), pos.y.as_f32());
                            this.open_image_export_popover(ids.clone(), anchor, None, cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::CopyAi => {
                        let ids = sel_ids.clone();
                        let key = "ctx:copy-ai";
                        let shortcut = command_combo_label("item.copy_ai");
                        let item = menu_item(
                            key,
                            IconName::Sparkles,
                            crate::i18n::t("复制给 Agent"),
                            Some(shortcut.as_str()),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.copy_ai_selection(&ids, cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::CopyFilePath => {
                        let ids = sel_ids.clone();
                        let key = "ctx:copy-path";
                        let item = menu_item(
                            key,
                            IconName::FolderOpen,
                            crate::i18n::t("复制文件路径"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.copy_item_file_paths(&ids, cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Copy(label) => {
                        let ids = sel_ids.clone();
                        let copy_article = primary_kind == Some(ItemKind::Article) && n == 1;
                        let key = "ctx:copy";
                        let copy_hint = command_combo_label("item.copy");
                        let item = menu_item(
                            key,
                            IconName::Copy,
                            label,
                            Some(copy_hint.as_str()),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if copy_article {
                                this.clip_reader_copy(cx);
                            } else {
                                this.bg.send(Job::CopyItems(ids.clone()));
                            }
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::CopyUrl => {
                        let Some(url) = primary_url.clone() else {
                            continue;
                        };
                        let key = "ctx:copy-url";
                        let item = menu_item(
                            key,
                            IconName::Link,
                            crate::i18n::t("复制原网页链接"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                            this.show_notice(crate::i18n::t("已复制链接").into());
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Reveal => {
                        let pid = primary_id.clone();
                        let key = "ctx:finder";
                        let item = menu_item(
                            key,
                            IconName::FolderOpen,
                            crate::i18n::t(crate::platform::caps().reveal_in_file_manager_label),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::RevealInFinder(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenExternal => {
                        let pid = primary_id.clone();
                        let key = "ctx:open";
                        let item = menu_item(
                            key,
                            IconName::ExternalLink,
                            crate::i18n::t("用默认应用打开"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::OpenExternal(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::FolderPicker(label) => {
                        let key = "ctx:folder";
                        let folder_hint = command_combo_label("item.folder");
                        let item = menu_item(
                            key,
                            IconName::Folder,
                            label,
                            Some(folder_hint.as_str()),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            this.open_picker_for_selection(false, window, cx);
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Restore => {
                        let ids = sel_ids.clone();
                        let key = "ctx:restore";
                        let item = menu_item(
                            key,
                            IconName::RotateCcw,
                            crate::i18n::t("恢复"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.restore_items(ids.clone(), cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Trash(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:trash";
                        let delete_hint = command_combo_label("item.trash");
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            label,
                            Some(delete_hint.as_str()),
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.request_trash(ids.clone(), cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Purge => {
                        let ids = sel_ids.clone();
                        let key = "ctx:purge";
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            crate::i18n::t("彻底删除"),
                            None,
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_purge_dialog(ids.clone(), cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    // 文件夹 / 标签 / 回收站导航的条目不会出现在条目菜单里。
                    _ => {}
                }
            }
        }
    }
}
