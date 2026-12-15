//! Overlay menu_items.

use super::*;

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
        let mut plan = item_menu_plan(
            &sel,
            primary_kind,
            primary_url.as_deref(),
            primary_video_ready,
            in_trash,
            !self.collection.folders.is_empty(),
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
                        let item = menu_item(
                            key,
                            icon,
                            open_label(kind),
                            Some("Space"),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.navigation.context_menu = None;
                            if let Some(ix) = this.collection.items.iter().position(|i| i.id == pid) {
                                this.open_any(ix, window, cx);
                            }
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::CompareWindow => {
                        let pid = primary_id.clone();
                        let key = "ctx:compare";
                        let item = menu_item(
                            key,
                            IconName::AppWindow,
                            crate::i18n::t("在独立对照窗中打开"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.navigation.context_menu = None;
                            let anchor = crate::ui::compare_window::window_center_global(window);
                            this.open_compare_window_gallery(&pid, Some(anchor), cx);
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
                            crate::i18n::t("下载视频")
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
                            this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
                            this.bg.send(Job::OpenVideo(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::TrimVideoFile => {
                        let pid = primary_id.clone();
                        let key = "ctx:video-trim";
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            crate::i18n::t("删除本地视频（仅保留封面）"),
                            None,
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.context_menu = None;
                            this.delete_local_video_keep_poster(pid.clone(), None, cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenUrl => {
                        let Some(url) = primary_url.clone() else {
                            continue;
                        };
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
                            this.navigation.context_menu = None;
                            this.bg.send(Job::OpenUrl(url.clone()));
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
                                this.navigation.context_menu = None;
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
                                this.navigation.context_menu = None;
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
                            IconName::Download,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.context_menu = None;
                            this.export_items(ids.clone(), cx);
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
                            this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
                            this.bg.send(Job::OpenExternal(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::FolderPicker(label) => {
                        panel.push(menu_section(label, &p), menu_metrics::SECTION_H);
                        let folders = self.collection.folders.clone();
                        let mut tree: Vec<(String, String, usize)> = Vec::new();
                        fn walk(
                            folders: &[Folder],
                            parent: Option<&str>,
                            depth: usize,
                            out: &mut Vec<(String, String, usize)>,
                        ) {
                            for f in folders.iter().filter(|f| f.parent.as_deref() == parent) {
                                out.push((f.id.clone(), f.name.clone(), depth));
                                walk(folders, Some(f.id.as_str()), depth + 1, out);
                            }
                        }
                        walk(&folders, None, 0, &mut tree);
                        let mut rows: Vec<AnyElement> = Vec::new();
                        for (fid, fname, depth) in tree {
                            let key = format!("ctx:mv:{fid}");
                            let hover = self.hover_value(&key);
                            let tint = crate::folder_tint_for(&folders, &fid);
                            let ids_mv = sel_ids.clone();
                            rows.push(
                                h_flex()
                                    .id(key.clone())
                                    .flex_shrink_0()
                                    .h(px(menu_metrics::FOLDER_ROW_H))
                                    .pl(px(
                                        menu_metrics::ROW_PAD_X + depth as f32 * metrics::SPACE_12
                                    ))
                                    .pr(px(menu_metrics::FOLDER_ROW_RADIUS))
                                    .gap(px(metrics::SPACE_6))
                                    .rounded(px(menu_metrics::FOLDER_ROW_RADIUS))
                                    .bg(alpha_mul(p.hover, hover))
                                    .items_center()
                                    .cursor_pointer()
                                    .child(icon_el(IconName::Folder, 13., tint))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .text_size(px(12.))
                                            .text_color(p.text_secondary)
                                            .text_ellipsis()
                                            .child(fname),
                                    )
                                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.navigation.context_menu = None;
                                        this.add_items_to_folder(ids_mv.clone(), fid.clone(), cx);
                                    }))
                                    .into_any_element(),
                            );
                        }
                        let (list, h) = menu_folder_list("ctx:folders", rows);
                        panel.push(list, h);
                    }
                    MenuEntry::Restore => {
                        let ids = sel_ids.clone();
                        let key = "ctx:restore";
                        let item = menu_item(
                            key,
                            IconName::RotateCcw,
                            crate::i18n::t("恢复到图库"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.context_menu = None;
                            this.bg.send(Job::Restore(ids.clone()));
                            this.show_notice(crate::i18n::t("已恢复到图库").into());
                            cx.notify();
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
                            this.navigation.context_menu = None;
                            this.request_trash(ids.clone(), cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Purge => {
                        let ids = sel_ids.clone();
                        let key = "ctx:purge";
                        let delete_hint = command_combo_label("item.trash");
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            crate::i18n::t("彻底删除…"),
                            Some(delete_hint.as_str()),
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

    /// 文件夹右键菜单：整理操作与危险删除分块。
    pub(super) fn build_folder_context_menu(
        &mut self,
        panel: &mut MenuPanel,
        id: crate::api::FolderId,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let is_child = self
            .collection.folders
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.parent.as_ref())
            .is_some();

        for block in folder_menu_plan(is_child) {
            panel.block();
            for entry in block {
                match entry {
                    MenuEntry::NewSubfolder => {
                        let id_sub = id.clone();
                        let name_sub = name.clone();
                        let key = "ctx:f:sub";
                        let item = menu_item(
                            key,
                            IconName::FolderPlus,
                            crate::i18n::t("新建子文件夹…"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.open_new_folder_dialog(
                                    Some(id_sub.clone()),
                                    Some(name_sub.clone()),
                                    window,
                                    cx,
                                );
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::RenameFolder => {
                        let id_ren = id.clone();
                        let name_ren = name.clone();
                        let key = "ctx:f:ren";
                        let item = menu_item(
                            key,
                            IconName::Pencil,
                            crate::i18n::t("重命名…"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.open_rename_folder_dialog(
                                    id_ren.clone(),
                                    name_ren.clone(),
                                    window,
                                    cx,
                                );
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::MoveToRoot => {
                        let id_root = id.clone();
                        let name_root = name.clone();
                        let key = "ctx:f:root";
                        let item = menu_item(
                            key,
                            IconName::FolderInput,
                            crate::i18n::t("移至根目录"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.context_menu = None;
                            this.bg.send(Job::MoveFolder {
                                id: id_root.clone(),
                                new_parent: None,
                            });
                            this.show_notice(crate::i18n::tf("已将「{name_root}」移至根目录", &[("name_root", format!("{}", name_root))]));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::FolderColor => {
                        self.push_folder_color_section(&mut *panel, &id, cx);
                    }
                    MenuEntry::DeleteFolder => {
                        let id_del = id.clone();
                        let name_del = name.clone();
                        let key = "ctx:f:del";
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            crate::i18n::t("删除文件夹…"),
                            None,
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_delete_folder_dialog(
                                id_del.clone(),
                                name_del.clone(),
                                cx,
                            );
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    _ => {}
                }
            }
        }
    }

    /// 设置文件夹图标颜色：先本地立即生效，后台落盘后由文件夹刷新统一校正。
    pub(super) fn apply_folder_color(
        &mut self,
        id: crate::api::FolderId,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.navigation.context_menu = None;
        let color = color.map(|c| c.to_ascii_uppercase());
        if let Some(folder) = self.collection.folders.iter_mut().find(|f| f.id == id) {
            folder.color = color.clone();
        }
        self.bg.send(Job::SetFolderColor { id, color });
        cx.notify();
    }

    fn apply_palette_color(&mut self, id: String, color: Option<String>, quiet: bool, cx: &mut Context<Self>) {
        if quiet {
            self.navigation.context_menu = None;
            if let Some(repo) = self.quiet.repos.iter_mut().find(|r| r.id == id) {
                repo.color = color;
                self.persist_quiet_repos();
            }
            cx.notify();
        } else {
            self.apply_folder_color(id, color, cx);
        }
    }

    /// 「文件夹颜色」区块：标题行（含「恢复默认」）+ 8 色色板。
    ///
    /// 右键菜单的 `MenuEntry::FolderColor` 与左键图标色板浮层共用同一套 UI；
    /// 选中后经 `apply_folder_color` 落盘，若浮层正开着则选色后立即收起。
    pub(super) fn push_folder_color_section(
        &mut self,
        panel: &mut MenuPanel,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        self.push_color_section(panel, id, false, cx);
    }

    pub(super) fn push_quiet_color_section(&mut self, panel: &mut MenuPanel, id: &str, cx: &mut Context<Self>) {
        self.push_color_section(panel, id, true, cx);
    }

    fn push_color_section(&mut self, panel: &mut MenuPanel, id: &str, quiet: bool, cx: &mut Context<Self>) {
        let p = self.palette;
        let current = if quiet {
            self.quiet.repos.iter().find(|r| r.id == id).and_then(|r| r.color.clone())
        } else {
            self.collection.folders.iter().find(|f| f.id == id).and_then(|f| f.color.clone())
        };
        // 标题行右侧放「恢复默认」，把整行宽度留给下方 8 个色块。
        let reset_key = "ctx:f:color:default";
        let reset_hover = self.hover_value(reset_key);
        let id_reset = id.to_string();
        panel.push(
            h_flex()
                .flex_shrink_0()
                .h(px(menu_metrics::SECTION_H))
                .px(px(menu_metrics::ROW_PAD_X))
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(menu_metrics::SECTION_FONT))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child(if quiet { crate::i18n::t("图标颜色") } else { crate::i18n::t("文件夹颜色") }),
                )
                .child(
                    div()
                        .id(reset_key)
                        .text_size(px(11.))
                        .text_color(mix(p.text_tertiary, p.text, reset_hover))
                        .when(current.is_none(), |d| d.text_color(p.text))
                        .cursor_pointer()
                        .child(crate::i18n::t("恢复默认"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "ctx:f:color:default",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apply_palette_color(id_reset.clone(), None, quiet, cx);
                        })),
                ),
            menu_metrics::SECTION_H,
        );
        let mut swatches = h_flex()
            .flex_shrink_0()
            .h(px(menu_metrics::ROW_H))
            .px(px(menu_metrics::ROW_PAD_X))
            .gap(px(4.))
            .items_center();
        for hex in FOLDER_COLORS {
            let value = format!("#{hex:06X}");
            let active = current.as_deref() == Some(value.as_str());
            let value_click = value.clone();
            let id_click = id.to_string();
            swatches = swatches.child(
                div()
                    .id(format!("ctx:f:color:{value}"))
                    .w(px(16.))
                    .h(px(16.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .bg(hex_to_hsla(&value))
                    .border_2()
                    .border_color(if active {
                        p.text
                    } else {
                        alpha_mul(p.text, 0.0)
                    })
                    .cursor_pointer()
                    .hover(|s| s.border_color(p.text_secondary))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apply_palette_color(id_click.clone(), Some(value_click.clone()), quiet, cx);
                        },
                    )),
            );
        }
        panel.push(swatches, menu_metrics::ROW_H);
    }

    // ---------- 文件夹颜色左键浮层 ----------
}
