//! Overlay menu.

use super::*;

impl AppView {
    /// Quiet 图库三个入口（QuietImage / AppleImage / QuietBatch）共用的文件夹树行渲染：
    /// 统一按结构化 `(id, name, depth)` 走 `menu_item_tree`，缩进不进入文案。
    fn push_quiet_import_folders<F>(
        &mut self,
        menu: &mut MenuPanel,
        key_prefix: &str,
        cx: &mut Context<Self>,
        on_pick: F,
    ) where
        F: Fn(&mut Self, crate::api::FolderId, &mut Context<Self>) + Clone + 'static,
    {
        for (ix, choice) in
            quiet_import_folder_choices(&self.collection.folders).into_iter().enumerate()
        {
            let key = format!("{key_prefix}:{ix}");
            let folder_id = choice.id.clone();
            #[allow(unused_mut)]
            let mut item = menu_item_tree(
                &key,
                IconName::Folder,
                choice.name,
                choice.depth,
                &self.palette,
                self.hover_value(&key),
                cx,
            )
            .on_click(cx.listener({
                let on_pick = on_pick.clone();
                let folder_id = folder_id.clone();
                move |this, _: &ClickEvent, _, cx| {
                    this.close_context_menu();
                    on_pick(this, folder_id.clone(), cx);
                }
            }));
            #[cfg(feature = "devtools")]
            if key_prefix == "ctx:qg-folder" && ix == 0 {
                item = item.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_import_folder_first.clone(),
                ));
            }
            menu.push(item, menu_metrics::ROW_H);
        }
    }

    pub fn render_context_menu(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cm = match self.navigation.context_menu.clone() {
            Some(cm) => cm,
            None => {
                self.clear_inline_video_menu_bounds();
                return None;
            }
        };
        let p = self.palette;
        // InlineVideo 菜单宽度/高度与原生层排除矩形取自同一份纯计划；其余菜单沿用固定宽度。
        let inline_plan = super::inline_video_menu::inline_video_menu_plan_for(
            Some(&cm),
            self.video.active_video.as_ref(),
            self.viewport_w,
        );
        let inline_layout = inline_plan.as_ref().map(|plan| {
            super::inline_video_menu::place_inline_video_menu(
                plan,
                (cm.pos.x.as_f32(), cm.pos.y.as_f32()),
                (self.viewport_w, self.viewport_h),
            )
        });
        // 实测 bounds 只对当前 InlineVideo 菜单生效：其它菜单/首帧前一律清空。
        if inline_layout.is_none() {
            self.clear_inline_video_menu_bounds();
        }
        let inline_probe = inline_layout.as_ref().map(|_| {
            crate::ui::media_notes_panel::append_bounds_probe(
                self.video.inline_video_menu_bounds.clone(),
                cx.weak_entity(),
            )
        });
        let has_copy_ai = inline_plan.is_none()
            && crate::ui::menu::context_menu_has_copy_ai(&cm.kind)
            && !matches!(
                &cm.kind,
                ContextMenuKind::Item(_) if self.navigation.nav == NavSel::Trash
            )
            && !matches!(
                &cm.kind,
                ContextMenuKind::Folder { name, .. } if is_folder_color_popover_name(name)
            );
        let mut menu_w = match &inline_plan {
            Some(plan) => plan.width,
            None if has_copy_ai => crate::ui::menu::copy_ai_menu_width(
                &command_combo_label("item.copy_ai"),
                self.viewport_w,
            ),
            None => menu_metrics::WIDTH,
        };
        // 先按内容建菜单，再用真实预估高度定位；只有预估高度超过可用高度才限高滚动。
        let mut menu = menu_panel("ctx-menu", menu_w);
        let button = super::toolbar_menu::button_anchor(&cm.kind);
        match cm.kind {
            ContextMenuKind::ToolbarTrash | ContextMenuKind::BatchMore | ContextMenuKind::ClipImageMore { .. } => {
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
                        if entry == MenuEntry::CopyAi {
                            let tag_name = name.clone();
                            let key = "ctx:t:copy-ai";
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
                                this.copy_ai_tag(&tag_name, cx);
                            }));
                            menu.push(item, menu_metrics::ROW_H);
                        }
                        if entry == MenuEntry::ChangeIcon {
                            let tag_name = name.clone();
                            let key = "ctx:t:icon";
                            let item = menu_item(
                                key,
                                IconName::Palette,
                                crate::i18n::t("更改图标…"),
                                None,
                                false,
                                &p,
                                self.hover_value(key),
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| {
                                    this.close_context_menu();
                                    this.open_icon_picker(
                                        crate::state::icon_picker::IconPickerTarget::Tag(
                                            tag_name.clone(),
                                        ),
                                        window,
                                        cx,
                                    );
                                },
                            ));
                            menu.push(item, menu_metrics::ROW_H);
                        }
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
                let ai_key = "ctx:qg-copy-ai";
                let ai_shortcut = command_combo_label("item.copy_ai");
                let ai_item = menu_item(
                    ai_key,
                    IconName::Sparkles,
                    crate::i18n::t("复制给 Agent"),
                    Some(ai_shortcut.as_str()),
                    false,
                    &p,
                    self.hover_value(ai_key),
                    cx,
                )
                .on_click(cx.listener({
                    let abs = abs.clone();
                    let name = name.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.copy_ai_readonly_path(abs.clone(), name.clone(), cx);
                    }
                }));
                menu.push(ai_item, menu_metrics::ROW_H);
                let compare_key = "ctx:qg-compare";
                let compare_label = crate::i18n::t("在独立对照窗中打开");
                menu.note_content_width(crate::ui::menu::menu_item_content_width(
                    compare_label,
                    None,
                ));
                let compare_item = menu_item(
                    compare_key,
                    IconName::AppWindow,
                    compare_label,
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
                let abs_pick = abs.clone();
                self.push_quiet_import_folders(&mut menu, "ctx:qg-folder", cx, move |this, folder_id, cx| {
                    this.import_quiet_image(abs_pick.clone(), Some(folder_id), cx);
                });
            }
            ContextMenuKind::AppleImage {
                local_id,
                name,
                is_video: _,
            } => {
                let apple_ai_key = "ctx:apple-copy-ai";
                let apple_ai_shortcut = command_combo_label("item.copy_ai");
                let apple_ai_item = menu_item(
                    apple_ai_key,
                    IconName::Sparkles,
                    crate::i18n::t("复制给 Agent"),
                    Some(apple_ai_shortcut.as_str()),
                    false,
                    &p,
                    self.hover_value(apple_ai_key),
                    cx,
                )
                .on_click(cx.listener({
                    let local_id = local_id.clone();
                    let name = name.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.copy_ai_apple_image(local_id.clone(), name.clone(), cx);
                    }
                }));
                menu.push(apple_ai_item, menu_metrics::ROW_H);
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
                let local_pick = local_id.clone();
                self.push_quiet_import_folders(&mut menu, "ctx:apple-folder", cx, move |this, folder_id, cx| {
                    this.import_apple_by_local_id(&local_pick, Some(folder_id), cx);
                });
            }
            ContextMenuKind::QuietBatch { keys } => {
                menu.block();
                let batch_ai_key = "ctx:qg-batch-copy-ai";
                let batch_ai_shortcut = command_combo_label("item.copy_ai");
                let batch_ai = menu_item(
                    batch_ai_key,
                    IconName::Sparkles,
                    crate::i18n::t("复制给 Agent"),
                    Some(batch_ai_shortcut.as_str()),
                    false,
                    &p,
                    self.hover_value(batch_ai_key),
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_context_menu();
                    this.copy_ai_quiet_selection(cx);
                }));
                menu.push(batch_ai, menu_metrics::ROW_H);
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
                let keys_pick = keys.clone();
                self.push_quiet_import_folders(&mut menu, "ctx:qg-batch-folder", cx, move |this, folder_id, cx| {
                    this.import_quiet_selection(keys_pick.clone(), Some(folder_id), cx);
                });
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
                ready: _,
                file_path,
                source_url,
                bytes,
            } => {
                if let Some(plan) = inline_plan.as_ref() {
                    self.build_inline_video_menu(
                        &mut menu,
                        plan,
                        item_id,
                        video_id,
                        file_path,
                        source_url,
                        bytes,
                        cx,
                    );
                }
            }
        }

        // 长文案行（如「删除本地视频（仅保留封面）」）按同一 fit 规则自然放宽，
        // 仅 CopyAi 菜单生效；最小宽度与视口安全宽仍由 `fitted_menu_width` 约束。
        if has_copy_ai {
            menu.fit_content_width(self.viewport_w);
            menu_w = menu.width();
        }

        let (placed_x, placed_y, max_h) = if let Some(layout) = inline_layout {
            (layout.x, layout.y, layout.max_h)
        } else {
            let est_h = menu.est_height();
            let view = crate::overlay_pos::Rect::new(0.0, 0.0, self.viewport_w, self.viewport_h);
            let origin = if let Some((key, above)) = button {
                let Some(r) = self.navigation.tile_rects.get_visible(key, self.viewport_w, self.viewport_h) else {
                    self.close_context_menu();
                    return None;
                };
                (r.right() - menu_w, if above { r.y - est_h - metrics::SPACE_4 } else { r.bottom() + metrics::SPACE_4 })
            } else { (cm.pos.x.as_f32(), cm.pos.y.as_f32()) };
            let placed = crate::overlay_pos::clamp_into(
                origin,
                (menu_w, est_h),
                view,
            );
            let max_h = placed.max_height.unwrap_or_else(|| {
                crate::overlay_pos::height_from(view, placed.y).max(80.0)
            });
            (placed.x, placed.y, max_h)
        };
        menu.set_max_height(Some(max_h));
        let panel = menu.render(&p);

        let mut panel_host = div().absolute().left(px(placed_x)).top(px(placed_y));
        if let Some(probe) = inline_probe {
            panel_host = panel_host.child(probe);
        }
        panel_host = panel_host.child(panel);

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
                .child(panel_host),
        )
    }

    // ---------- 统一弹窗（新建/重命名/确认删除/回收站） ----------
}
