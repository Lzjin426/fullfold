//! Overlay menu.

use super::*;

impl AppView {
    pub fn render_context_menu(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cm = self.navigation.context_menu.clone()?;
        let p = self.palette;
        // 先按内容建菜单，再用真实预估高度定位；只有预估高度超过可用高度才限高滚动。
        let mut menu = menu_panel("ctx-menu", menu_metrics::WIDTH);
        let button = super::toolbar_menu::button_anchor(&cm.kind);
        match cm.kind {
            ContextMenuKind::ToolbarTrash | ContextMenuKind::BatchMore | ContextMenuKind::ClipImageMore { .. } | ContextMenuKind::AppleMore => {
                self.build_toolbar_menu(&mut menu, &cm.kind, cx);
            }
            ContextMenuKind::Item(primary_id) => {
                self.build_item_context_menu(&mut menu, primary_id, cx);
            }
            ContextMenuKind::ItemMore(primary_id) => {
                self.build_item_more_context_menu(&mut menu, primary_id, cx);
            }
            ContextMenuKind::DetailMore => {
                self.build_detail_more_context_menu(&mut menu, cx);
            }
            ContextMenuKind::FolderMore { id, name } => {
                self.build_folder_more_context_menu(&mut menu, id, name, cx);
            }
            ContextMenuKind::Folder { id, name } => {
                if is_folder_color_popover_name(&name) {
                    // 左键图标色板浮层：只有色板区块；锚点已在打开时贴到图标右侧。
                    self.push_folder_color_section(&mut menu, &id, cx);
                } else {
                    self.build_folder_context_menu(&mut menu, id, name, cx);
                }
            }
            ContextMenuKind::Tag(name) => {
                for block in tag_menu_plan() {
                    menu.block();
                    for entry in block {
                        if entry == MenuEntry::DeleteTag {
                            let tag_name = name.clone();
                            let key = "ctx:t:del";
                            let item = menu_item(
                                key,
                                IconName::Trash,
                                crate::i18n::t("删除标签…"),
                                None,
                                true,
                                &p,
                                self.hover_value(key),
                                cx,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_confirm_delete_tag_dialog(tag_name.clone(), cx);
                            }));
                            menu.push(item, menu_metrics::ROW_H);
                        }
                    }
                }
            }
            ContextMenuKind::TrashNav => {
                let trash_count = self.trash_total();
                for block in trash_nav_menu_plan() {
                    let mut pushed = false;
                    for entry in block {
                        match entry {
                            MenuEntry::RestoreAll if trash_count > 0 && !self.modal.has_pending_restore() => {
                                if !pushed {
                                    menu.block();
                                    pushed = true;
                                }
                                let key = "ctx:restore-all";
                                let item = menu_item(
                                    key,
                                    IconName::RotateCcw,
                                    crate::i18n::t("恢复整库回收站"),
                                    None,
                                    false,
                                    &p,
                                    self.hover_value(key),
                                    cx,
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.close_context_menu();
                                    this.restore_all_trash(cx);
                                }));
                                menu.push(item, menu_metrics::ROW_H);
                            }
                            MenuEntry::EmptyTrash if trash_count > 0 => {
                                if !pushed {
                                    menu.block();
                                    pushed = true;
                                }
                                let key = "ctx:empty-trash";
                                let item = menu_item(
                                    key,
                                    IconName::Trash,
                                    crate::i18n::t("清空回收站…"),
                                    None,
                                    true,
                                    &p,
                                    self.hover_value(key),
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.close_context_menu();
                                    this.open_confirm_empty_trash_dialog(cx);
                                }));
                                menu.push(item, menu_metrics::ROW_H);
                            }
                            _ => {}
                        }
                    }
                    if pushed {
                        // 区块可能为空：真正推入内容前才开启分隔块，避免空菜单多画线。
                    }
                }
            }
            ContextMenuKind::QuietImage { abs, name } => {
                // 文件名一行（弱化标题），下面直接给「导入到图库」的目标文件夹。
                menu.block();
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(name.clone()),
                        ),
                    menu_metrics::SECTION_H,
                );
                let compare_key = "ctx:qg-compare";
                let compare_item = menu_item(
                    compare_key,
                    IconName::AppWindow,
                    crate::i18n::t("在独立对照窗中打开"),
                    None,
                    false,
                    &p,
                    self.hover_value(compare_key),
                    cx,
                )
                .on_click(cx.listener({
                    let abs = abs.clone();
                    let name = name.clone();
                    move |this, _: &ClickEvent, window, cx| {
                        this.close_context_menu();
                        let anchor = crate::ui::compare_window::window_center_global(window);
                        this.open_compare_window_quiet(
                            abs.clone(),
                            Some(name.clone()),
                            None,
                            Some(anchor),
                            cx,
                        );
                        cx.notify();
                    }
                }));
                menu.push(compare_item, menu_metrics::ROW_H);
                menu.block();
                menu.push(menu_section(crate::i18n::t("导入到图库"), &p), menu_metrics::SECTION_H);
                let key = "ctx:qg-inbox";
                let mut inbox = menu_item(
                    key,
                    IconName::Inbox,
                    crate::i18n::t("收件箱（默认）"),
                    None,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                )
                .on_click(cx.listener({
                    let abs = abs.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.import_quiet_image(abs.clone(), None, cx);
                    }
                }));
                #[cfg(feature = "devtools")]
                {
                    inbox = inbox.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.quiet_import_inbox_row.clone(),
                    ));
                }
                menu.push(inbox, menu_metrics::ROW_H);
                for (ix, (folder_id, label)) in
                    quiet_import_folder_choices(&self.collection.folders).into_iter().enumerate()
                {
                    let key = format!("ctx:qg-folder:{ix}");
                    let mut item = menu_item(
                        key.as_str(),
                        IconName::Folder,
                        label,
                        None,
                        false,
                        &p,
                        self.hover_value(&key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let abs = abs.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.import_quiet_image(abs.clone(), Some(folder_id.clone()), cx);
                        }
                    }));
                    #[cfg(feature = "devtools")]
                    if ix == 0 {
                        item = item.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_import_folder_first.clone(),
                        ));
                    }
                    menu.push(item, menu_metrics::ROW_H);
                }
            }
            ContextMenuKind::AppleImage {
                local_id,
                name,
                is_video,
            } => {
                menu.block();
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(if is_video {
                                    crate::i18n::tf("iCloud 照片视频 · {name}", &[("name", name.clone())])
                                } else {
                                    crate::i18n::tf("iCloud 照片 · {name}", &[("name", name.clone())])
                                }),
                        ),
                    menu_metrics::SECTION_H,
                );
                menu.block();
                menu.push(
                    menu_section(crate::i18n::t("导入到图库"), &p),
                    menu_metrics::SECTION_H,
                );
                let key = "ctx:apple-inbox";
                menu.push(
                    menu_item(
                        key,
                        IconName::Inbox,
                        crate::i18n::t("收件箱（默认）"),
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let local_id = local_id.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.import_apple_by_local_id(&local_id, None, cx);
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                for (ix, (folder_id, label)) in
                    quiet_import_folder_choices(&self.collection.folders).into_iter().enumerate()
                {
                    let key = format!("ctx:apple-folder:{ix}");
                    menu.push(
                        menu_item(
                            key.as_str(),
                            IconName::Folder,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(&key),
                            cx,
                        )
                        .on_click(cx.listener({
                            let local_id = local_id.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.close_context_menu();
                                this.import_apple_by_local_id(&local_id, Some(folder_id.clone()), cx);
                            }
                        })),
                        menu_metrics::ROW_H,
                    );
                }
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .pt(px(2.))
                        .text_size(px(10.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("只复制到 Fullfold 图库，不会改动系统相册")),
                    22.0,
                );
            }
            ContextMenuKind::QuietBatch { keys } => {
                menu.block();
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::tf("已选 {} 张", &[("0", format!("{}", keys.len()))])),
                        ),
                    menu_metrics::SECTION_H,
                );
                menu.block();
                menu.push(menu_section(crate::i18n::t("批量导入到图库"), &p), menu_metrics::SECTION_H);
                let key = "ctx:qg-batch-inbox";
                menu.push(
                    menu_item(
                        key,
                        IconName::Inbox,
                        crate::i18n::t("收件箱（默认）"),
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let keys = keys.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.import_quiet_selection(keys.clone(), None, cx);
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                for (ix, (folder_id, label)) in
                    quiet_import_folder_choices(&self.collection.folders).into_iter().enumerate()
                {
                    let key = format!("ctx:qg-batch-folder:{ix}");
                    menu.push(
                        menu_item(
                            key.as_str(),
                            IconName::Folder,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(&key),
                            cx,
                        )
                        .on_click(cx.listener({
                            let keys = keys.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.close_context_menu();
                                this.import_quiet_selection(
                                    keys.clone(),
                                    Some(folder_id.clone()),
                                    cx,
                                );
                            }
                        })),
                        menu_metrics::ROW_H,
                    );
                }
            }
            ContextMenuKind::MediaImageNote { item_id, x, y } => {
                let target = crate::state::media_notes::MediaNoteTarget::image(item_id.clone());
                let has_draft = self.media_notes.drafts.contains_key(&target);
                let panel_open = self.media_notes.panel_open_for(&target);
                let key = "ctx:media-note:write";
                let write_label = if has_draft {
                    crate::i18n::t("继续编辑草稿")
                } else {
                    crate::i18n::t("在此标注")
                };
                let write_id = item_id.clone();
                let write_item = menu_item(
                    key,
                    IconName::MessageSquareText,
                    write_label,
                    None,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.close_context_menu();
                    this.media_notes_open_image_new(
                        crate::state::media_notes::MediaNoteTarget::image(write_id.clone()),
                        x,
                        y,
                        window,
                        cx,
                    );
                }));
                menu.push(write_item, menu_metrics::ROW_H);
                let key = "ctx:media-note:list";
                let list_label = if panel_open {
                    crate::i18n::t("收起标注")
                } else {
                    crate::i18n::t("查看标注")
                };
                let toggle_id = item_id.clone();
                let list_item = menu_item(
                    key,
                    IconName::PanelRight,
                    list_label,
                    None,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.close_context_menu();
                    this.toggle_media_notes_panel(
                        crate::state::media_notes::MediaNoteTarget::image(toggle_id.clone()),
                        cx,
                    );
                }));
                menu.push(list_item, menu_metrics::ROW_H);
            }
            ContextMenuKind::ReaderImageWidth { item_id, dest } => {
                let snapshot_mode = self
                    .clip_reader
                    .as_ref()
                    .is_some_and(|c| c.view_mode == crate::ui::reader_pane::ReaderViewMode::Snapshot);
                let can_pick_images = self.clip_reader.as_ref().is_some_and(|c| {
                    c.id == item_id
                        && c.item.as_ref().is_some_and(|i| {
                            i.kind == crate::api::ItemKind::Article
                                && !crate::image_adopt::article_image_dests(
                                    i,
                                    c.markdown.as_deref(),
                                )
                                .is_empty()
                        })
                });
                let entry = self.current_article_image_entry(&item_id, &dest);
                if can_pick_images || entry.is_some() {
                    menu.block();
                    if let Some((article_id, dest_key, state)) = entry {
                        let key = "ctx:reader-img-adopt";
                        let adopt = menu_item(
                            key,
                            IconName::Images,
                            crate::image_adopt::adopt_entry_label(state.as_ref()),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.request_adopt_article_image(article_id.clone(), dest_key.clone(), cx);
                            cx.notify();
                        }));
                        menu.push(adopt, menu_metrics::ROW_H);
                    }
                    if can_pick_images {
                        let key = "ctx:reader-img-pick";
                        let pick = menu_item(
                            key,
                            IconName::Images,
                            crate::i18n::t("挑选配图"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.open_image_pick_sheet(cx);
                        }));
                        menu.push(pick, menu_metrics::ROW_H);
                    }
                }
                if !snapshot_mode {
                    menu.block();
                    let key = "ctx:reader-img-reset";
                    let item = menu_item(
                        key,
                        IconName::RotateCcw,
                        crate::i18n::t("恢复默认宽度"),
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.reset_reader_image_width(&item_id, &dest, cx);
                        cx.notify();
                    }));
                    menu.push(item, menu_metrics::ROW_H);
                }
            }
            ContextMenuKind::QuietRepo { id, name, path } => {
                menu.block();
                self.push_quiet_color_section(&mut menu, &id, cx);
                if !is_folder_color_popover_name(&name) {
                    menu.block();
                    let scan_id = id.clone();
                    let key = "ctx:quiet-repo:scan";
                    let scan = menu_item(key, IconName::RefreshCw, crate::i18n::t("重新扫描"), None, false, &p, self.hover_value(key), cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            if !matches!(&this.navigation.nav, NavSel::QuietRepo(active) if active == &scan_id) {
                                this.set_nav(NavSel::QuietRepo(scan_id.clone()), window, cx);
                            }
                            if this.quiet.loaded_repo.as_deref() != Some(scan_id.as_str()) || !this.quiet.pending {
                                this.quiet.thumbs.clear_cloud();
                                this.request_quiet_repo_refresh(&scan_id);
                            }
                            this.show_notice(crate::i18n::t("正在刷新外部仓库…").into());
                            cx.notify();
                        }));
                    menu.push(scan, menu_metrics::ROW_H);
                    let key = "ctx:quiet-repo:reveal";
                    let reveal = menu_item(key, IconName::FolderOpen, crate::i18n::t(crate::platform::caps().reveal_in_file_manager_label), None, false, &p, self.hover_value(key), cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if crate::platform::shell::reveal_in_file_manager(std::path::Path::new(&path)).is_err() {
                                this.show_notice(crate::i18n::t("无法在文件管理器中显示仓库").into());
                            }
                            cx.notify();
                        }));
                    menu.push(reveal, menu_metrics::ROW_H);
                    menu.block();
                    let key = "ctx:quiet-repo:remove";
                    let mut remove_item = menu_item(key, IconName::Trash, crate::i18n::t("移除外部仓库"), None, true, &p, self.hover_value(key), cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            this.remove_quiet_repo(&id, window, cx);
                        }));
                    #[cfg(feature = "devtools")]
                    {
                        remove_item = remove_item.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_repo_remove_item.clone(),
                        ));
                    }
                    menu.push(remove_item, menu_metrics::ROW_H);
                }
            }
            ContextMenuKind::InlineVideo {
                item_id,
                video_id,
                is_first_video: _,
                ready,
                file_path,
                source_url,
                bytes,
            } => {
                menu.block();
                if self.video.active_video.as_ref().is_some_and(|(id, vid)| id == &item_id && vid == &video_id) {
                    let target = (item_id.clone(), video_id.clone());
                    let key = "ctx:iv:stop";
                    menu.push(menu_item(key, IconName::Minimize2, crate::i18n::t("收起播放器"),
                        None, false, &p, self.hover_value(key), cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if this.video.active_video.as_ref() == Some(&target) {
                                this.video.deactivate_video();
                                this.refresh_video_ui(cx);
                            }
                            cx.notify();
                        })), menu_metrics::ROW_H);
                }
                if ready {
                    if let Some(path) = file_path.clone() {
                        let key = "ctx:iv:reveal";
                        let reveal = menu_item(
                            key,
                            IconName::FolderOpen,
                            crate::i18n::t("定位本地视频文件"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::RevealPath { path: path.clone() });
                            cx.notify();
                        }));
                        menu.push(reveal, menu_metrics::ROW_H);

                        let key = "ctx:iv:sys";
                        let open_path = file_path.clone().unwrap();
                        let sys = menu_item(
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
                            this.bg.send(Job::OpenPath(open_path.clone()));
                            cx.notify();
                        }));
                        menu.push(sys, menu_metrics::ROW_H);
                    }

                    let (rid, rvid) = (item_id.clone(), video_id.clone());
                    let key = "ctx:iv:redl";
                    let redl = menu_item(
                        key,
                        IconName::Download,
                        crate::i18n::t("重新下载高清原片"),
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.start_video_download_at(
                            rid.clone(),
                            Some(rvid.clone()),
                            true,
                            false,
                            cx,
                        );
                    }));
                    menu.push(redl, menu_metrics::ROW_H);
                } else {
                    let (did, dvid) = (item_id.clone(), video_id.clone());
                    let key = "ctx:iv:dl";
                    let dl = menu_item(
                        key,
                        IconName::Download,
                        crate::i18n::t("下载到本地"),
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.start_video_download_at(
                            did.clone(),
                            Some(dvid.clone()),
                            false,
                            true,
                            cx,
                        );
                    }));
                    menu.push(dl, menu_metrics::ROW_H);
                }

                if let Some(url) = source_url {
                    let key = "ctx:iv:copy";
                    let copy = menu_item(
                        key,
                        IconName::Link,
                        crate::i18n::t("复制原视频链接"),
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                        this.show_notice(crate::i18n::t("已复制原视频链接").into());
                        cx.notify();
                    }));
                    menu.push(copy, menu_metrics::ROW_H);
                }

                if ready {
                    menu.block();
                    let label = if bytes > 0 {
                        crate::i18n::tf(
                            "删除本地视频仅留封面（{}）",
                            &[("0", crate::video_intake::bytes_label(bytes))],
                        )
                    } else {
                        crate::i18n::t("删除本地视频（仅保留封面）").to_string()
                    };
                    let key = "ctx:iv:trim";
                    let trim = menu_item(
                        key,
                        IconName::Trash,
                        label,
                        None,
                        true,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.delete_local_video_keep_poster(
                            item_id.clone(),
                            Some(video_id.clone()),
                            cx,
                        );
                    }));
                    menu.push(trim, menu_metrics::ROW_H);
                }
            }
        }

        let est_h = menu.est_height();
        let view = crate::overlay_pos::Rect::new(0.0, 0.0, self.viewport_w, self.viewport_h);
        let origin = if let Some((key, above)) = button {
            let Some(r) = self.navigation.tile_rects.get_visible(key, self.viewport_w, self.viewport_h) else {
                self.close_context_menu();
                return None;
            };
            (r.right() - menu_metrics::WIDTH, if above { r.y - est_h - metrics::SPACE_4 } else { r.bottom() + metrics::SPACE_4 })
        } else { (cm.pos.x.as_f32(), cm.pos.y.as_f32()) };
        let placed = crate::overlay_pos::clamp_into(
            origin,
            (menu_metrics::WIDTH, est_h),
            view,
        );
        let max_h = placed.max_height.unwrap_or_else(|| {
            crate::overlay_pos::height_from(view, placed.y).max(80.0)
        });
        menu.set_max_height(Some(max_h));
        let panel = menu.render(&p);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_context_menu();
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.close_context_menu();
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }),
                )
                .child(div().absolute().left(px(placed.x)).top(px(placed.y)).child(panel)),
        )
    }

    // ---------- 统一弹窗（新建/重命名/确认删除/回收站） ----------
}
