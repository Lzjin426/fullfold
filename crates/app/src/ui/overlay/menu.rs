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
        match cm.kind {
            ContextMenuKind::Item(primary_id) => {
                self.build_item_context_menu(&mut menu, primary_id, cx);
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
                for block in trash_nav_menu_plan() {
                    menu.block();
                    for entry in block {
                        if entry == MenuEntry::EmptyTrash {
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
                                this.open_confirm_empty_trash_dialog(cx);
                            }));
                            menu.push(item, menu_metrics::ROW_H);
                        }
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
                        this.navigation.context_menu = None;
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
                        this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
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
                                    crate::i18n::tf("Apple 照片视频 · {name}", &[("name", name.clone())])
                                } else {
                                    crate::i18n::tf("Apple 照片 · {name}", &[("name", name.clone())])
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
                            this.navigation.context_menu = None;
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
                                this.navigation.context_menu = None;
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
            ContextMenuKind::QuietBatch { rels } => {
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
                                .child(crate::i18n::tf("已选 {} 张", &[("0", format!("{}", rels.len()))])),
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
                        let rels = rels.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.navigation.context_menu = None;
                            this.import_quiet_selection(rels.clone(), None, cx);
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
                            let rels = rels.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.navigation.context_menu = None;
                                this.import_quiet_selection(
                                    rels.clone(),
                                    Some(folder_id.clone()),
                                    cx,
                                );
                            }
                        })),
                        menu_metrics::ROW_H,
                    );
                }
            }
            ContextMenuKind::ReaderImageWidth { item_id, dest } => {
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
                    this.navigation.context_menu = None;
                    this.reset_reader_image_width(&item_id, &dest, cx);
                    cx.notify();
                }));
                menu.push(item, menu_metrics::ROW_H);
            }
            ContextMenuKind::FolderAdd => {
                // 「文件夹 +」：新建文件夹恒可用；导入 Quiet 仓库需本机 CLI。
                let has_cli = match &self.quiet_bin_cache {
                    Some(bin) => bin.is_some(),
                    None => {
                        let bin = crate::quiet_cli::find_quiet_bin();
                        let has = bin.is_some();
                        self.quiet_bin_cache = Some(bin);
                        has
                    }
                };
                for item in folder_add_menu_items(self.space, has_cli) {
                    let (key, icon) = match item.entry {
                        FolderAddEntry::NewFolder => ("ctx:folder-add:new", IconName::FolderPlus),
                        FolderAddEntry::ImportQuiet => {
                            ("ctx:folder-add:quiet", IconName::FolderInput)
                        }
                    };
                    menu.block();
                    let hover = self.hover_value(key);
                    let mut row = div()
                        .id(key)
                        .h(px(40.))
                        .flex_shrink_0()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .rounded(px(menu_metrics::ROW_RADIUS))
                        .bg(alpha_mul(p.hover, if item.enabled { hover } else { 0.0 }))
                        .flex()
                        .items_center()
                        .gap(px(menu_metrics::ROW_PAD_X))
                        .opacity(if item.enabled { 1.0 } else { 0.5 })
                        .child(match item.entry {
                            FolderAddEntry::ImportQuiet => {
                                quiet_icon_el(menu_metrics::ICON, p.text_secondary)
                                    .into_any_element()
                            }
                            FolderAddEntry::NewFolder => {
                                icon_el(icon, menu_metrics::ICON, p.text_secondary)
                                    .into_any_element()
                            }
                        })
                        .child(
                            v_flex()
                                .min_w(px(0.))
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(menu_metrics::FONT))
                                        .text_color(p.text)
                                        .child(item.label),
                                )
                                .when_some(item.hint, |d, hint| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.text_tertiary)
                                            .child(hint),
                                    )
                                }),
                        );
                    if item.enabled {
                        row = row
                            .cursor_pointer()
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.navigation.context_menu = None;
                                match item.entry {
                                    FolderAddEntry::NewFolder => {
                                        this.open_new_folder_dialog(None, None, window, cx);
                                    }
                                    FolderAddEntry::ImportQuiet => {
                                        this.open_quiet_repo_picker(cx);
                                    }
                                }
                                cx.notify();
                            }));
                    }
                    #[cfg(feature = "devtools")]
                    {
                        let probe = match item.entry {
                            FolderAddEntry::NewFolder => {
                                self.devtools_hub.rects.folder_add_new.clone()
                            }
                            FolderAddEntry::ImportQuiet => {
                                self.devtools_hub.rects.folder_add_quiet.clone()
                            }
                        };
                        row = row.child(crate::devtools::rect_probe(probe));
                    }
                    menu.push(row, 40.0);
                }
                if !has_cli {
                    // 禁用行之外再给一条可执行的解释，避免用户只看到灰行不知怎么办。
                    menu.push(
                        div()
                            .px(px(menu_metrics::ROW_PAD_X))
                            .pt(px(2.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("在 Quiet 的「设置 → 连接 Agent」里安装连接组件后即可导入")),
                        26.0,
                    );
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
                            this.navigation.context_menu = None;
                            if !matches!(&this.navigation.nav, NavSel::QuietRepo(active) if active == &scan_id) {
                                this.set_nav(NavSel::QuietRepo(scan_id.clone()), window, cx);
                            }
                            if this.quiet.loaded_repo.as_deref() != Some(scan_id.as_str()) || !this.quiet.pending {
                                this.quiet.thumbs.clear_cloud();
                                this.request_quiet_repo_scan(&scan_id);
                            }
                            this.show_notice(crate::i18n::t("正在刷新外部仓库…").into());
                            cx.notify();
                        }));
                    menu.push(scan, menu_metrics::ROW_H);
                    let key = "ctx:quiet-repo:reveal";
                    let reveal = menu_item(key, IconName::FolderOpen, crate::i18n::t(crate::platform::caps().reveal_in_file_manager_label), None, false, &p, self.hover_value(key), cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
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
                            this.navigation.context_menu = None;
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
                        this.navigation.context_menu = None;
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
                        this.navigation.context_menu = None;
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
                        this.navigation.context_menu = None;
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
                        this.navigation.context_menu = None;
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
        let placed = crate::overlay_pos::clamp_into(
            (cm.pos.x.as_f32(), cm.pos.y.as_f32()),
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
                        this.navigation.context_menu = None;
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
                        this.navigation.context_menu = None;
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
