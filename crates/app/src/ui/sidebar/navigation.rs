//! Sidebar navigation groups.

use super::*;

impl AppView {
    pub(super) fn render_sidebar_navigation(&mut self, fullscreen: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let nav = self.navigation.nav.clone();
        let mut folders = self.collection.folders.clone();
        folders.sort_by(|a, b| nat_cmp(&a.name, &b.name));
        let tags = self.collection.tags.clone();
        let row_text_default = crate::palette::sidebar_row_text(&p);
        let accent = p.accent;
        let accent_soft = p.accent_soft;
        let mut scroll = v_flex()
            .id("side-scroll")
            .track_focus(&self.sidebar_focus)
            .flex_none()
            .min_h_full()
            .w_full()
            .px(px(10.))
            .gap(px(1.));

        // 1. 系统导航组（按 剪藏 / 图库 空间切换）
        let focused = super::navigation_focus::sidebar_focus_ring_visible(
            self.sidebar_focus.is_focused(window),
            window.last_input_was_keyboard(),
        );
        for (index, (label, icon, target)) in self.system_sidebar_rows().iter().cloned().enumerate() {
            let key = format!("nav:{label}");
            let selected = nav == target;
            let hover = self.hover_value(&key);
            let fg = if selected { p.text } else { row_text_default };
            let icon_fg = if selected {
                p.text
            } else {
                p.text_secondary
            };
            let count = match target {
                NavSel::Unread => Some(self.collection.counts.unread),
                NavSel::Inbox => Some(self.collection.counts.inbox),
                NavSel::All => Some(self.collection.counts.all),
                NavSel::Highlighted => Some(self.collection.counts.highlighted),
                NavSel::Uncategorized => Some(self.collection.counts.uncategorized),
                NavSel::Archived => Some(self.collection.counts.archived),
                NavSel::Trash => Some(self.collection.counts.trashed),
                _ => None,
            };
            let always_count = matches!(
                target,
                NavSel::Inbox | NavSel::Archived | NavSel::Unread | NavSel::All
            );
            let nav_target = target.clone();
            let mut row = self
                .row_shell(&key, 0., selected, hover, fullscreen)
                .when(focused && index == self.sidebar_focus_index, |row| {
                    row.border_1().border_color(accent)
                })
                .child(icon_el(icon, metrics::ICON_TOOLBAR, icon_fg))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                        .text_color(fg)
                        .child(crate::i18n::t(label)),
                )
                .children(count.filter(|c| *c > 0 || always_count).map(|c| {
                    div()
                        .text_size(px(12.))
                        .text_color(crate::palette::sidebar_section_text(&p))
                        .child(fmt_num(c))
                }))
                .on_hover(cx.listener({
                    let key = key.clone();
                    move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_nav(nav_target.clone(), window, cx);
                }));

            #[cfg(feature = "devtools")]
            if target == NavSel::Inbox {
                row = row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.sidebar_inbox_row.clone(),
                ));
            }

            scroll = scroll.child(row);
        }

        // 1.5 Quiet 仓库（仅图像空间）：通过分栏右侧 + 加入的只读图库来源。
        // 支持多个仓库并存（同名不同路径也允许）；目录失效时显示「失联」，
        // 右键只移除引用、绝不删 Quiet 文件。
        if self.space == AppSpace::Gallery {
            let add_key = "nav:quiet-add";
            let add_hover = self.hover_value(add_key);
            #[allow(unused_mut)]
            let mut add_btn = div()
                .id(add_key)
                .w(px(22.))
                .h(px(22.))
                .rounded(px(crate::palette::RADIUS_CHIP))
                .bg(alpha_mul(p.hover, add_hover))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(
                    IconName::Plus,
                    metrics::ICON_ROW,
                    mix(crate::palette::sidebar_section_text(&p), p.text, add_hover),
                ))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("nav:quiet-add", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    let pos = ev.position();
                    this.open_external_add_menu_at(
                        Some((pos.x.as_f32(), pos.y.as_f32())),
                        cx,
                    );
                }));
            #[cfg(feature = "devtools")]
            {
                add_btn = add_btn.relative().child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.sidebar_external_add.clone(),
                ));
            }
            let header = h_flex()
                .id("nav:quiet-repos-header")
                .mt(px(16.))
                .mb(px(4.))
                .pl(px(10.))
                .pr(px(4.))
                .h(px(24.))
                .items_center()
                .justify_between()
                .child(sidebar_section_label(crate::i18n::t("外部仓库"), &p))
                .child(add_btn);
            scroll = scroll.child(header);
            let repos = self.quiet.repos.clone();
            for (_repo_ix, repo) in repos.iter().enumerate() {
                let key = format!("nav:quiet-repo:{}", repo.id);
                let hover_progress = self.quiet_hover_progress(&key, &repo.name);
                let selected = matches!(&nav, NavSel::QuietRepo(id) if id == &repo.id);
                let quiet_motion =
                    crate::ui::quiet_gallery_view::quiet_icon_upright(selected, hover_progress);
                let hover = self.hover_value(&key);
                let fg = if selected { p.text } else { row_text_default };
                let icon_fg = crate::ui::quiet_gallery_view::external_repo_color(
                    repo.kind,
                    repo.color.as_deref(),
                    &repo.id,
                );
                let count = if repo.kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos {
                    let foreground = crate::platform::apple_photos::active_foreground_epoch();
                    if !self.quiet.apple.count_is_current(foreground)
                        || (selected && self.apple_content_unverified())
                    {
                        None
                    } else if selected {
                        self.quiet.phase.total()
                    } else {
                        self.quiet.repo_counts.get(&repo.id).copied()
                    }
                } else {
                    self.quiet.repo_counts.get(&repo.id).copied()
                };
                let browsing = selected
                    && (self.quiet.pending
                        || matches!(
                            self.quiet.phase,
                            crate::ui::quiet_gallery_view::QuietGalleryPhase::Loading
                        ));
                let id_for_icon = repo.id.clone();
                let id_for_nav = repo.id.clone();
                let id_for_rclick = repo.id.clone();
                let name_for_rclick = crate::ui::quiet_gallery_view::quiet_repo_display_name(&repo);
                let path_for_rclick = repo.path.clone();
                let mut row = self
                    .row_shell(&key, 0., selected, hover, fullscreen)
                    .child(
                        div().id(format!("nav:quiet-icon:{}", repo.id))
                            .w(px(SIDEBAR_ICON_SLOT)).h(px(22.)).flex_shrink_0()
                            .flex().items_center().justify_center().cursor_pointer()
                            .child(crate::ui::quiet_gallery_view::external_repo_icon(
                                repo.kind,
                                metrics::ICON_SIDEBAR_BRAND,
                                icon_fg,
                                quiet_motion,
                                p.is_dark,
                            ))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.show_context_menu(ContextMenu {
                                    kind: ContextMenuKind::QuietRepo {
                                        id: id_for_icon.clone(),
                                        name: crate::ui::overlay::FOLDER_COLOR_POPOVER_MARKER.to_string(),
                                        path: String::new(),
                                    },
                                    pos: point(ev.position().x + px(8.), ev.position().y - px(32.)),
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                            .text_color(if repo.available { fg } else { p.text_tertiary })
                            .text_ellipsis()
                            .child(crate::ui::quiet_gallery_view::quiet_repo_display_name(&repo)),
                    )
                    .when(!repo.available, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(p.danger)
                                .child(crate::i18n::t("失联")),
                        )
                    })
                    .when(repo.available && count.is_some(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(crate::palette::sidebar_section_text(&p))
                                .child(fmt_num(count.unwrap_or_default())),
                        )
                    })
                    .when(repo.available && count.is_none() && browsing, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(crate::palette::sidebar_section_text(&p))
                                .child("…"),
                        )
                    })
                    .on_hover(cx.listener({
                        let key = key.clone();
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            this.set_quiet_row_hover(&key, *h, cx);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_nav(NavSel::QuietRepo(id_for_nav.clone()), window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.show_context_menu(ContextMenu {
                                kind: ContextMenuKind::QuietRepo {
                                    id: id_for_rclick.clone(),
                                    name: name_for_rclick.clone(),
                                    path: path_for_rclick.clone(),
                                },
                                pos: ev.position,
                            });
                            #[cfg(feature = "devtools")]
                            {
                                this.dev_dirty = true;
                            }
                            cx.notify();
                        }),
                    );
                #[cfg(feature = "devtools")]
                if _repo_ix == 0 {
                    row = row.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.sidebar_quiet_repo_first.clone(),
                    ));
                }
                // 首次导入的一次性入场：淡入 + 2px 轻位移；只改视觉，不占布局。
                let row = match self.quiet_enter_progress(&repo.id, &repo.name) {
                    Some(progress) => {
                        let (dy, opacity) = crate::motion::quiet_enter_frame(progress);
                        div()
                            .relative()
                            .top(px(dy))
                            .opacity(opacity)
                            .w_full()
                            .child(row)
                            .into_any_element()
                    }
                    None => row.into_any_element(),
                };
                scroll = scroll.child(row).children(self.render_apple_sidebar_children(repo, selected, fullscreen, cx));
            }
        }

        // 2. 文件夹分组（拖文件夹到此标题可提回根目录；右侧 + 新建根文件夹）
        {
            let add_key = "nav:new-folder";
            let add_hover = self.hover_value(add_key);
            scroll = scroll.child(
                h_flex()
                    .id("nav:folders-header")
                    .mt(px(16.))
                    .mb(px(4.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .h(px(24.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .border_1()
                    .border_color(transparent())
                    .items_center()
                    .justify_between()
                    .drag_over::<DragFolder>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(|this, drag: &DragFolder, _, cx| {
                        this.bg.send(Job::MoveFolder {
                            id: drag.id.clone(),
                            new_parent: None,
                        });
                        this.show_notice(crate::i18n::tf("已将「{}」移至根目录", &[("0", format!("{}", drag.name))]));
                        cx.notify();
                    }))
                    .child(sidebar_section_label(crate::i18n::t("文件夹"), &p))
                    .child({
                        #[allow(unused_mut)]
                        let mut add_btn = div()
                            .id(add_key)
                            .w(px(22.))
                            .h(px(22.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(alpha_mul(p.hover, add_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::Plus,
                                metrics::ICON_ROW,
                                mix(crate::palette::sidebar_section_text(&p), p.text, add_hover),
                            ))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("nav:new-folder", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            // 剪藏页与图像页统一：点「+」直接打开新建文件夹弹窗，
                            // 外部图库接入只走上方独立的「外部仓库 +」，不再弹二级菜单。
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                match crate::ui::overlay::folder_add_action(this.space) {
                                    crate::ui::overlay::FolderAddAction::OpenNewFolderDialog => {
                                        this.start_inline_new_folder(None, window, cx);
                                    }
                                }
                            }));
                        #[cfg(feature = "devtools")]
                        {
                            add_btn = add_btn.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.sidebar_folder_add.clone(),
                            ));
                        }
                        add_btn
                    }),
            );
        }

        // 构建可折叠的文件夹树
        let mut tree: Vec<(String, String, usize, usize, bool, Option<String>)> = Vec::new();
        fn walk(
            folders: &[Folder],
            collapsed: &std::collections::HashSet<String>,
            parent: Option<&str>,
            depth: usize,
            out: &mut Vec<(String, String, usize, usize, bool, Option<String>)>,
        ) {
            for f in folders.iter().filter(|f| f.parent.as_deref() == parent) {
                let has_children = folders
                    .iter()
                    .any(|c| c.parent.as_deref() == Some(f.id.as_str()));
                out.push((
                    f.id.clone(),
                    f.name.clone(),
                    depth,
                    f.item_count,
                    has_children,
                    f.color.clone(),
                ));
                if has_children && !collapsed.contains(&f.id) {
                    walk(folders, collapsed, Some(f.id.as_str()), depth + 1, out);
                }
            }
        }
        walk(&folders, &self.navigation.collapsed_folders, None, 0, &mut tree);
        let inline_mode = self.navigation.inline_folder.as_ref().map(|e| e.mode.clone());
        if matches!(inline_mode, Some(super::folder_edit::InlineFolderMode::New { parent: None })) {
            scroll = scroll.children(self.render_inline_folder_row(0, cx));
        }

        for (id, name, depth, count, has_children, color) in &tree {
            if matches!(&inline_mode, Some(super::folder_edit::InlineFolderMode::Rename { id: rid, .. }) if rid == id) {
                scroll = scroll.children(self.render_inline_folder_row(*depth, cx));
                continue;
            }
            let key = format!("nav:folder:{id}");
            // 文件夹是独立视图：选中态只取当前导航，点 A→B 直接单选切换，不叠加筛选条件。
            let selected = matches!(&nav, NavSel::Folder(selected_id) if selected_id == id);
            let hover = self.hover_value(&key);
            let target = NavSel::Folder(id.clone());
            let indent = *depth as f32 * 14.0;
            let tint = folder_tint(color.as_deref(), id);
            let fg = if selected { p.text } else { row_text_default };
            let is_collapsed = self.navigation.collapsed_folders.contains(id);

            let id_for_toggle = id.clone();
            let id_for_drop_items = id.clone();
            let id_for_drop_folder = id.clone();
            let id_for_drop_ext = id.clone();
            let id_for_rclick = id.clone();
            let name_for_rclick = name.clone();
            let id_for_dbl = id.clone();
            let name_for_dbl = name.clone();
            let drag_payload = DragFolder {
                id: id.clone(),
                name: name.clone(),
            };

            // 折叠箭头只在有子文件夹时占位，并放在名称右侧、数量左侧，
            // 让所有行的左侧图标轴线与右侧数字列都保持对齐。
            let chevron = if *has_children {
                Some(
                    div()
                        .id(format!("nav:fold-exp:{id}"))
                        .w(px(18.))
                        .h(px(20.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(icon_el(
                            if is_collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            },
                            metrics::ICON_INLINE,
                            crate::palette::sidebar_section_text(&p),
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if !this.navigation.collapsed_folders.remove(&id_for_toggle) {
                                    this.navigation.collapsed_folders.insert(id_for_toggle.clone());
                                }
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                )
            } else {
                None
            };

            let id_for_icon = id.clone();
            let icon_key = format!("nav:folder-icon:{id}");
            let icon_hover = self.hover_value(&icon_key);

            let mut folder_row =
                self.row_shell(&key, indent, selected, hover, fullscreen)
                    .child(
                        // 左键点图标弹颜色浮层（不触发整行筛选）；hover 给图标一个极淡的圆角壳。
                        div()
                            .id(icon_key)
                            .w(px(SIDEBAR_ICON_SLOT))
                            .h(px(22.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .bg(alpha_mul(p.hover, icon_hover))
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, SIDEBAR_ICON_SLOT, tint))
                            .on_hover(cx.listener({
                                let key = format!("nav:folder-icon:{id}");
                                move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    // 复用右键菜单槽位弹「只含色板」的浮层：
                                    // Esc / 点外关闭 / 单键不穿透全部继承既有机制。
                                    this.show_context_menu(
                                        crate::ui::overlay::folder_color_popover_menu(
                                            id_for_icon.clone(),
                                            ev.position,
                                        ),
                                    );
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                            .text_color(fg)
                            .text_ellipsis()
                            .child(name.clone()),
                    )
                    .children(chevron)
                    .when(*count > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(crate::palette::sidebar_section_text(&p))
                                .child(fmt_num(*count)),
                        )
                    })
                    // 1. 允许拖拽素材到此文件夹直接归类
                    .drag_over::<DragItems>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, drag: &DragItems, _, cx| {
                        this.add_items_to_folder(
                            drag.ids.clone(),
                            id_for_drop_items.clone(),
                            cx,
                        );
                    }))
                    // 2. 允许拖拽外部文件直接导入并归入此文件夹
                    .drag_over::<ExternalPaths>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                        let ps = paths.paths().to_vec();
                        this.interaction.drag_count = 0;
                        if !ps.is_empty() && this.lib.is_some() {
                            this.start_import_into(
                                vec![crate::api::ImportSource::Paths(ps)],
                                Some(id_for_drop_ext.clone()),
                            );
                        }
                        cx.notify();
                    }))
                    // 3. 允许拖动文件夹自身调整父子层级
                    .on_drag(drag_payload, move |d, offset, _, cx| {
                        cx.new(|_| DragGhost {
                            label: d.name.clone(),
                            icon: IconName::Folder,
                            accent,
                            pad: crate::drag_pill_pad(offset),
                        })
                    })
                    .drag_over::<DragFolder>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, drag: &DragFolder, _, cx| {
                        if drag.id != id_for_drop_folder {
                            this.bg.send(Job::MoveFolder {
                                id: drag.id.clone(),
                                new_parent: Some(id_for_drop_folder.clone()),
                            });
                            this.navigation.collapsed_folders.remove(&id_for_drop_folder);
                            cx.notify();
                        }
                    }))
                    .on_hover(cx.listener({
                        let key = key.clone();
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            if ev.click_count >= 2 {
                                this.start_inline_rename_folder(id_for_dbl.clone(), name_for_dbl.clone(), window, cx);
                            } else {
                                this.set_nav(target.clone(), window, cx);
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.show_context_menu(ContextMenu {
                                kind: ContextMenuKind::Folder {
                                    id: id_for_rclick.clone(),
                                    name: name_for_rclick.clone(),
                                },
                                pos: ev.position,
                            });
                            cx.notify();
                        }),
                    );
            #[cfg(feature = "devtools")]
            if tree.first().map(|t| t.0.as_str()) == Some(id.as_str()) {
                folder_row = folder_row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.sidebar_folder_first.clone(),
                ));
            }
            scroll = scroll.child(folder_row);
            if matches!(&inline_mode, Some(super::folder_edit::InlineFolderMode::New { parent: Some(pid) }) if pid == id) {
                scroll = scroll.children(self.render_inline_folder_row(*depth + 1, cx));
            }
        }

        // 3. 标签分组（设置 → 存储与数据「侧栏显示标签」关闭时仅收起入口，标签数据不删）
        if self.settings.sidebar_show_tags {
            // 3. 标签分组（支持右侧 + 新建标签、拖素材到标签行一键打标、右键删除、超 10 个展开/收起）
            {
                let add_tag_key = "nav:new-tag";
                let add_tag_hover = self.hover_value(add_tag_key);
                scroll = scroll.child(
                    h_flex()
                        .id("nav:tags-header")
                        .mt(px(16.))
                        .mb(px(4.))
                        .pl(px(10.))
                        .pr(px(4.))
                        .h(px(24.))
                        .items_center()
                        .justify_between()
                        .child(sidebar_section_label(crate::i18n::t("标签"), &p))
                        .child(
                            div()
                                .id(add_tag_key)
                                .w(px(22.))
                                .h(px(22.))
                                .rounded(px(crate::palette::RADIUS_CHIP))
                                .bg(alpha_mul(p.hover, add_tag_hover))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icon_el(
                                    IconName::Plus,
                                    metrics::ICON_ROW,
                                    mix(crate::palette::sidebar_section_text(&p), p.text, add_tag_hover),
                                ))
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("nav:new-tag", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.start_inline_new_tag(window, cx);
                                })),
                        ),
                );
            }

            if matches!(
                self.navigation.inline_folder.as_ref().map(|e| &e.mode),
                Some(super::folder_edit::InlineFolderMode::NewTag)
            ) {
                scroll = scroll.children(self.render_inline_folder_row(0, cx));
            }

            let shown = if self.navigation.tags_expanded {
                tags.len()
            } else {
                tags.len().min(10)
            };
            for (tag_ix, tc) in tags.iter().take(shown).enumerate() {
                let key = format!("nav:tag:{}", tc.name);
                // 选中态派生自唯一条件状态（标签芯片），点一次加芯片、再点一次移除。
                let selected = self.navigation.conds.has_tag(&tc.name);
                let hover = self.hover_value(&key);
                let target = NavSel::Tag(tc.name.clone());
                let name = tc.name.clone();
                let name_for_drop = tc.name.clone();
                let name_for_rclick = tc.name.clone();
                let count = tc.count;
                let fg = if selected { p.text } else { row_text_default };
                scroll = scroll.child(
                    self.row_shell(&key, 0., selected, hover, fullscreen)
                        .child(
                            div()
                                .w(px(SIDEBAR_ICON_SLOT))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(
                                    IconName::Hash,
                                    metrics::ICON_ROW,
                                    if selected {
                                        p.accent
                                    } else {
                                        crate::palette::sidebar_section_text(&p)
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(13.))
                                .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                                .text_color(fg)
                                .text_ellipsis()
                                .child(name),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(crate::palette::sidebar_section_text(&p))
                                .child(fmt_num(count)),
                        )
                        .drag_over::<DragItems>(move |s, _, _, _| {
                            s.bg(accent_soft).border_color(accent)
                        })
                        .on_drop(cx.listener(move |this, drag: &DragItems, _, cx| {
                            this.add_tag_to_items(drag.ids.clone(), name_for_drop.clone(), cx);
                        }))
                        .on_hover(cx.listener({
                            let key = key.clone();
                            move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.show_context_menu(ContextMenu {
                                    kind: ContextMenuKind::Tag(name_for_rclick.clone()),
                                    pos: ev.position,
                                });
                                cx.notify();
                            }),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.set_nav(target.clone(), window, cx);
                        }))
                        .when(tag_ix == 0, |d| {
                            #[cfg(feature = "devtools")]
                            {
                                d.child(crate::devtools::rect_probe(
                                    self.devtools_hub.rects.sidebar_tag_first.clone(),
                                ))
                            }
                            #[cfg(not(feature = "devtools"))]
                            {
                                d
                            }
                        }),
                );
            }
            if tags.len() > 10 {
                let more_key = "nav:tags-more";
                let more_hover = self.hover_value(more_key);
                let expanded = self.navigation.tags_expanded;
                let label = if expanded {
                    crate::i18n::t("收起标签").to_string()
                } else {
                    crate::i18n::tf("展开其余 {} 个标签…", &[("0", format!("{}", tags.len() - shown))])
                };
                scroll = scroll.child(
                    div()
                        .id(more_key)
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(alpha_mul(p.hover, more_hover))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .cursor_pointer()
                        .child(label)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("nav:tags-more", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.tags_expanded = !expanded;
                            cx.notify();
                        })),
                );
            }
        }

        scroll = scroll.child(div().h(px(12.)).flex_shrink_0());
        crate::ui::shared::keyboard_scroll::keyboard_scroll_column("sidebar-scroll", &self.sidebar_focus_scroll, scroll)
    }
}
