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
                                "删除标签…",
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
                                "清空回收站…",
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
                                .child(name),
                        ),
                    menu_metrics::SECTION_H,
                );
                menu.block();
                menu.push(menu_section("导入到图库", &p), menu_metrics::SECTION_H);
                let key = "ctx:qg-inbox";
                let mut inbox = menu_item(
                    key,
                    IconName::Inbox,
                    "收件箱（默认）",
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
            ContextMenuKind::QuietPreview { abs, name, rel } => {
                // 只读菜单：在文件夹中显示 / 复制图片 / 复制路径 / 打开所属文档位置。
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
                                .child(name),
                        ),
                    menu_metrics::SECTION_H,
                );
                menu.block();
                let key = "ctx:qg-prev-reveal";
                menu.push(
                    menu_item(
                        key,
                        IconName::FolderOpen,
                        "在文件夹中显示",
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
                            this.bg.send(crate::bg::Job::RevealPath { path: abs.clone() });
                            cx.notify();
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                let key = "ctx:qg-prev-copy-img";
                menu.push(
                    menu_item(
                        key,
                        IconName::Copy,
                        "复制图片",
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
                            this.bg.send(crate::bg::Job::CopyQuietImage { path: abs.clone() });
                            cx.notify();
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                let key = "ctx:qg-prev-copy-path";
                menu.push(
                    menu_item(
                        key,
                        IconName::Link,
                        "复制路径",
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
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                abs.display().to_string(),
                            ));
                            this.show_notice("已复制图片路径".into());
                            cx.notify();
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                if let Some(doc) = self.quiet.owners.get(rel.as_str()).cloned() {
                    let key = "ctx:qg-prev-doc";
                    menu.push(
                        menu_item(
                            key,
                            IconName::FileText,
                            "打开所属文档所在位置",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener({
                            let doc = doc.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.navigation.context_menu = None;
                                if let Some(root) = this.quiet.root.clone() {
                                    let mut path = root;
                                    for part in doc.split('/') {
                                        if !part.is_empty() {
                                            path.push(part);
                                        }
                                    }
                                    this.bg.send(crate::bg::Job::RevealPath { path });
                                }
                                cx.notify();
                            }
                        })),
                        menu_metrics::ROW_H,
                    );
                }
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
                for item in folder_add_menu_items(has_cli) {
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
                            .child("安装 Quiet 桌面版后即可导入"),
                        26.0,
                    );
                }
            }
            ContextMenuKind::QuietRepo { id, name, path } => {
                // 仓库条目右键：只允许移除引用，绝不触碰 Quiet 文件。
                menu.block();
                menu.push(
                    v_flex()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .py(px(4.))
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(menu_metrics::FONT))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .max_w(px(200.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(10.5))
                                .text_color(p.text_tertiary)
                                .child(path.clone()),
                        ),
                    menu_metrics::SECTION_H + 22.0,
                );
                menu.block();
                let key = "ctx:quiet-repo:remove";
                let hover = self.hover_value(key);
                let id_for_click = id.clone();
                let mut remove_item =
                    menu_item(key, IconName::Trash, "移除此仓库", None, true, &p, hover, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.navigation.context_menu = None;
                            this.remove_quiet_repo(&id_for_click, window, cx);
                        }));
                #[cfg(feature = "devtools")]
                {
                    remove_item = remove_item.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.quiet_repo_remove_item.clone(),
                    ));
                }
                menu.push(remove_item, menu_metrics::ROW_H);
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .pt(px(2.))
                        .text_size(px(10.5))
                        .text_color(p.text_tertiary)
                        .child("仅移除侧栏引用，不删除 Quiet 库文件"),
                    26.0,
                );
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
