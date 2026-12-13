//! Content popup.

use super::*;

impl AppView {
    pub fn render_root_popup(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let kind = self.navigation.popup?;
        let p = self.palette;
        let now = Instant::now();
        let prog = self.navigation.popup_anim.value(now);
        let frame = overlay_frame(prog);
        let is_gallery = self.space == AppSpace::Gallery;
        let panel_w = match kind {
            PopupKind::ImportMenu => menu_metrics::WIDTH,
            PopupKind::Filter => {
                if is_gallery {
                    268.0
                } else {
                    menu_metrics::WIDTH
                }
            }
            PopupKind::ReaderMore => menu_metrics::WIDTH,
            PopupKind::ReaderShare => 248.0,
        };
        let is_reader_menu = matches!(kind, PopupKind::ReaderMore | PopupKind::ReaderShare);
        let top_y = if is_reader_menu { 54.0 } else { 48.0 };
        // 只有预估内容超过可用高度才限高滚动；短弹层保持自然高度，绝不留白。
        // 上限给足（720），让图库筛选这类中长弹层在常见窗口高度下完整展开；
        // 真正超高时由 MenuPanel 在保留圆角外壳的前提下滚动内容。
        let max_h = (self.viewport_h - top_y - metrics::SPACE_16)
            .min(720.0)
            .max(80.0);
        let mut menu = menu_panel("pop-panel", panel_w);
        menu.set_max_height(Some(max_h));

        match kind {
            PopupKind::Filter => {
                let sorts: &[(Sort, &str)] = if is_gallery {
                    &[
                        (Sort::AddedDesc, "最近添加"),
                        (Sort::AddedAsc, "最早添加"),
                        (Sort::TitleAsc, "标题 A → Z"),
                        (Sort::TitleDesc, "标题 Z → A"),
                        (Sort::SizeDesc, "文件从大到小"),
                        (Sort::SizeAsc, "文件从小到大"),
                    ]
                } else {
                    &[
                        (Sort::AddedDesc, "最近添加"),
                        (Sort::AddedAsc, "最早添加"),
                        (Sort::TitleAsc, "标题 A → Z"),
                        (Sort::TitleDesc, "标题 Z → A"),
                    ]
                };
                menu.block();
                menu.push(menu_section("排序方式", &p), menu_metrics::SECTION_H);
                for &(s, label) in sorts {
                    let active = self.navigation.sort == s;
                    let key = format!("pop:sort:{s:?}");
                    let hover = self.hover_value(&key);
                    let row = menu_choice_item(&key, label, active, &p, hover, cx).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigation.sort = s;
                            // 排序是独立偏好：只改排序（不动侧栏/窗口）也要立刻落盘。
                            this.save_preferences();
                            this.request_query(true);
                            this.hist_push();
                            this.restart_view_fade();
                            cx.notify();
                        }),
                    );
                    menu.push(row, menu_metrics::ROW_H);
                }

                let avail_w =
                    (panel_w - menu_metrics::PANEL_PAD * 2.0 - metrics::SPACE_8).max(80.0);
                // 整理状态：未分类（无文件夹）/ 未标签（无标签），可同时勾选取交集。
                // 它们是普通条件芯片，不再依赖「全部」导航，条件条上可直接移除。
                {
                    menu.block();
                    menu.push(menu_section("整理状态", &p), menu_metrics::SECTION_H);
                    let mut state_row = h_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_4))
                        .flex_wrap()
                        .flex_shrink_0();
                    let mut widths = Vec::new();
                    for (key_suffix, label, active, flag) in [
                        ("uncategorized", "未分类", self.navigation.conds.uncategorized, 0u8),
                        ("untagged", "未标签", self.navigation.conds.untagged, 1u8),
                    ] {
                        let key = format!("pop:state:{key_suffix}");
                        let hover = self.hover_value(&key);
                        widths.push(est_text_width(label, 11.5) + metrics::SPACE_20);
                        state_row = state_row.child(
                            filter_chip_shell(&key, active, hover, &p)
                                .child(label)
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if flag == 0 {
                                        this.navigation.conds.uncategorized = !this.navigation.conds.uncategorized;
                                    } else {
                                        this.navigation.conds.untagged = !this.navigation.conds.untagged;
                                    }
                                    this.request_query(true);
                                    this.hist_push();
                                    cx.notify();
                                })),
                        );
                    }
                    let h =
                        wrapped_height(widths, avail_w, 24.0, metrics::SPACE_4, metrics::SPACE_4);
                    menu.push(state_row, h);
                }
                // 类型：仅当当前空间实际存在多种类型时出现（视频类目接入后自动生效）；
                // 类型与空间一一对应的今天不渲染，避免出现无效果的假控件。
                {
                    let mut kinds: Vec<ItemKind> = self.navigation.conds.kinds.clone();
                    for item in self.collection.items.iter() {
                        if !kinds.contains(&item.kind) {
                            kinds.push(item.kind);
                        }
                    }
                    // 有已选类型芯片时也保持露出（否则收窄后无法在弹层里取消）。
                    if kinds.len() >= 2 || !self.navigation.conds.kinds.is_empty() {
                        menu.block();
                        menu.push(menu_section("类型", &p), menu_metrics::SECTION_H);
                        let mut kind_row = h_flex()
                            .px(px(metrics::SPACE_4))
                            .gap(px(metrics::SPACE_4))
                            .flex_wrap()
                            .flex_shrink_0();
                        let mut widths = Vec::new();
                        for (kind, label) in [
                            (ItemKind::Image, "图像"),
                            (ItemKind::Article, "剪藏"),
                            (ItemKind::Video, "视频"),
                        ] {
                            let active = self.navigation.conds.kinds.contains(&kind);
                            let key = format!("pop:kind:{label}");
                            let hover = self.hover_value(&key);
                            widths.push(est_text_width(label, 11.5) + metrics::SPACE_20);
                            kind_row = kind_row.child(
                                filter_chip_shell(&key, active, hover, &p)
                                    .child(label)
                                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.navigation.conds.toggle_kind(kind);
                                        this.request_query(true);
                                        this.hist_push();
                                        cx.notify();
                                    })),
                            );
                        }
                        let h = wrapped_height(
                            widths,
                            avail_w,
                            24.0,
                            metrics::SPACE_4,
                            metrics::SPACE_4,
                        );
                        menu.push(kind_row, h);
                    }
                }
                if !self.collection.tags.is_empty() {
                    menu.block();
                    menu.push(menu_section("标签筛选", &p), menu_metrics::SECTION_H);
                    let mut chip_widths = Vec::new();
                    let mut tag_wrap = h_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_4))
                        .flex_wrap()
                        .flex_shrink_0();
                    for tc in self.collection.tags.iter().take(24) {
                        let name = tc.name.clone();
                        let active = self.navigation.conds.has_tag(&name);
                        let key = format!("pop:tag:{name}");
                        let hover = self.hover_value(&key);
                        chip_widths.push(
                            est_text_width(&format!("#{name}"), 11.5) + metrics::SPACE_20,
                        );
                        tag_wrap = tag_wrap.child(
                            filter_chip_shell(&key, active, hover, &p)
                                .child(format!("#{name}"))
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.navigation.conds.toggle_tag(&name);
                                    this.request_query(true);
                                    this.hist_push();
                                    cx.notify();
                                })),
                        );
                    }
                    let h = wrapped_height(
                        chip_widths,
                        avail_w,
                        24.0,
                        metrics::SPACE_4,
                        metrics::SPACE_4,
                    );
                    menu.push(tag_wrap, h);
                }

                if is_gallery {
                    menu.block();
                    menu.push(menu_section("主色（12 色）", &p), menu_metrics::SECTION_H);
                    // 固定 6 列 × 2 行网格：每格等宽、色块居中，两行严格对齐。
                    let cell_w = color_cell_width(avail_w);
                    let mut color_grid = v_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_6))
                        .flex_shrink_0();
                    for chunk in POPUP_COLORS.chunks(POPUP_COLOR_COLS) {
                        let mut row = h_flex().h(px(24.)).flex_shrink_0();
                        for (hex, _) in chunk {
                            let active = self.navigation.conds.colors.iter().any(|c| c == hex);
                            let key = format!("pop:color:{hex}");
                            let hover = self.hover_value(&key);
                            let swatch = hex_to_hsla(hex);
                            let hex = hex.to_string();
                            row = row.child(
                                div().w(px(cell_w)).h_full().flex().justify_center().child(
                                    div()
                                        .id(key.clone())
                                        .w(px(24.))
                                        .h(px(24.))
                                        .rounded(px(12.))
                                        .p(px(metrics::SPACE_2))
                                        .border_2()
                                        .border_color(if active {
                                            p.text
                                        } else if hover > 0.01 {
                                            alpha_mul(p.text_tertiary, 0.5 * hover)
                                        } else {
                                            transparent()
                                        })
                                        .cursor_pointer()
                                        .child(
                                            div()
                                                .size_full()
                                                .rounded(px(10.))
                                                .bg(swatch)
                                                .border_1()
                                                .border_color(p.card_border),
                                        )
                                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.navigation.conds.toggle_color(&hex);
                                                this.request_query(true);
                                                this.hist_push();
                                                cx.notify();
                                            },
                                        )),
                                ),
                            );
                        }
                        color_grid = color_grid.child(row);
                    }
                    let rows = POPUP_COLORS.len().div_ceil(POPUP_COLOR_COLS);
                    let h = list_natural_height(rows, 24.0, metrics::SPACE_6);
                    menu.push(color_grid, h);
                    menu.push(menu_section("格式", &p), menu_metrics::SECTION_H);
                    let mut ext_row = h_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_4))
                        .flex_wrap()
                        .flex_shrink_0();
                    let mut ext_widths = Vec::new();
                    for ext in POPUP_EXTS.iter() {
                        let active = self.navigation.conds.exts.iter().any(|e| e == ext);
                        let key = format!("pop:ext:{ext}");
                        let hover = self.hover_value(&key);
                        let ext = ext.to_string();
                        ext_widths.push(
                            est_text_width(&ext.to_uppercase(), 11.5) + metrics::SPACE_20,
                        );
                        ext_row = ext_row.child(
                            filter_chip_shell(&key, active, hover, &p)
                                .child(ext.to_uppercase())
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.navigation.conds.toggle_ext(&ext);
                                    this.request_query(true);
                                    this.hist_push();
                                    cx.notify();
                                })),
                        );
                    }
                    let h = wrapped_height(
                        ext_widths,
                        avail_w,
                        24.0,
                        metrics::SPACE_4,
                        metrics::SPACE_4,
                    );
                    menu.push(ext_row, h);
                }

            }
            PopupKind::ImportMenu => {
                menu.block();
                if let Some(fid) = self.current_folder_id() {
                    let fname = self
                        .collection.folders
                        .iter()
                        .find(|f| f.id == fid)
                        .map(|f| f.name.clone())
                        .unwrap_or_default();
                    if !fname.is_empty() {
                        menu.push(
                            menu_section(format!("将自动归入「{fname}」"), &p),
                            menu_metrics::SECTION_H,
                        );
                    }
                }
                {
                    let key = String::from("pop:import:paste");
                    let hover = self.hover_value(&key);
                    let row = menu_item(
                        &key,
                        IconName::ClipboardPaste,
                        "从剪贴板粘贴",
                        None,
                        false,
                        &p,
                        hover,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_popup();
                        // 与 Cmd/Ctrl+V、全局捕获同一条入口：视频链接优先秒存。
                        if this.paste_video_link(cx) {
                            cx.notify();
                            return;
                        }
                        let folder = this.current_folder_id();
                        this.import_from_clipboard(folder, cx);
                        cx.notify();
                    }));
                    menu.push(row, menu_metrics::ROW_H);
                }
                let items = [("导入图片文件…", true), ("导入文件夹…", false)];
                for (label, files) in items {
                    let key = format!("pop:import:{files}");
                    let hover = self.hover_value(&key);
                    let row = menu_item(
                        &key,
                        if files {
                            IconName::FileImage
                        } else {
                            IconName::FolderOpen
                        },
                        label,
                        None,
                        false,
                        &p,
                        hover,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| {
                            this.close_popup();
                            let target_folder = this.current_folder_id();
                            cx.spawn(async move |this, cx| {
                                let picked: Vec<std::path::PathBuf> =
                                    crate::pick::images_or_folder(files).await;
                                if !picked.is_empty() {
                                    let _ = this.update(cx, |this, cx| {
                                        this.start_import_into(
                                            vec![crate::api::ImportSource::Paths(picked)],
                                            target_folder,
                                        );
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                        },
                    ));
                    menu.push(row, menu_metrics::ROW_H);
                }
            }
            PopupKind::ReaderMore => {
                menu.block();
                let clip = self.clip_reader.as_ref();
                let snapshot = clip.and_then(|c| c.snapshot.clone());
                for entry in reader_more_entries(snapshot.is_some()) {
                    let (key, icon, label) = match entry {
                        ReaderMoreEntry::Snapshot => {
                            ("pop:reader:snapshot", IconName::Globe, "打开离线网页快照")
                        }
                        ReaderMoreEntry::CopyMarkdown => {
                            ("pop:reader:copy-md", IconName::Copy, "复制 Markdown")
                        }
                        ReaderMoreEntry::CopyHtml => {
                            ("pop:reader:copy-html", IconName::ClipboardPaste, "复制 HTML")
                        }
                    };
                    let hover = self.hover_value(key);
                    let row = menu_item(key, icon, label, None, false, &p, hover, cx);
                    let row = match entry {
                        ReaderMoreEntry::Snapshot => {
                            let Some(path) = snapshot.clone() else {
                                continue;
                            };
                            row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.close_popup();
                                this.bg.send(Job::OpenPath(path.clone()));
                                this.show_notice("已在浏览器打开离线快照".into());
                                cx.notify();
                            }))
                        }
                        ReaderMoreEntry::CopyMarkdown => {
                            row.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_popup();
                                this.clip_reader_copy_markdown(cx);
                            }))
                        }
                        ReaderMoreEntry::CopyHtml => {
                            row.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_popup();
                                this.clip_reader_copy_html(cx);
                            }))
                        }
                    };
                    menu.push(row, menu_metrics::ROW_H);
                }
            }
            PopupKind::ReaderShare => {
                menu.block();
                menu.push(menu_section("导出与分享", &p), menu_metrics::SECTION_H);
                {
                    let key = String::from("pop:share:quiet");
                    let hover = self.hover_value(&key);
                    let id = self.clip_reader.as_ref().map(|c| c.id.clone());
                    let linked = self
                        .clip_reader
                        .as_ref()
                        .and_then(|c| c.item.as_ref())
                        .and_then(|item| item.quiet_doc.clone());
                    let (title, subtitle) = match &linked {
                        Some(_) => ("已在 Quiet 中", "打开 Quiet 文档 · 解除关联"),
                        None if self.quiet_integration.quiet_cli_missing => {
                            ("导出到 Quiet", "未检测到 Quiet 命令行 · 点击查看指引")
                        }
                        None => ("导出到 Quiet", "富文本文档 · 本地知识库"),
                    };
                    let row = div()
                        .id(key.clone())
                        .h(px(40.))
                        .flex_shrink_0()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .rounded(px(menu_metrics::ROW_RADIUS))
                        .bg(alpha_mul(p.hover, hover))
                        .flex()
                        .items_center()
                        .gap(px(menu_metrics::ROW_PAD_X))
                        .cursor_pointer()
                        .child(icon_el(IconName::Send, menu_metrics::ICON, p.accent))
                        .child(
                            v_flex()
                                .gap(px(metrics::SPACE_2))
                                .child(
                                    div()
                                        .text_size(px(menu_metrics::FONT))
                                        .text_color(p.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.text_tertiary)
                                        .child(subtitle),
                                ),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.close_popup();
                                if let Some(id) = id.clone() {
                                    this.open_quiet_export_dialog(vec![id], window, cx);
                                }
                                cx.notify();
                            },
                        ));
                    menu.push(row, 40.0);
                    // 已关联：追加 Quiet 版本历史入口（只读快照列表）。
                    if linked.is_some() {
                        if let Some(id) = self.clip_reader.as_ref().map(|c| c.id.clone()) {
                            let key = "pop:share:quiet-versions".to_string();
                            let hover = self.hover_value(&key);
                            let row = div()
                                .id(key.clone())
                                .h(px(40.))
                                .flex_shrink_0()
                                .px(px(menu_metrics::ROW_PAD_X))
                                .rounded(px(menu_metrics::ROW_RADIUS))
                                .bg(alpha_mul(p.hover, hover))
                                .flex()
                                .items_center()
                                .gap(px(menu_metrics::ROW_PAD_X))
                                .cursor_pointer()
                                .child(icon_el(
                                    IconName::FileClock,
                                    menu_metrics::ICON,
                                    p.text_secondary,
                                ))
                                .child(
                                    v_flex()
                                        .gap(px(metrics::SPACE_2))
                                        .child(
                                            div()
                                                .text_size(px(menu_metrics::FONT))
                                                .text_color(p.text)
                                                .child("Quiet 版本历史"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(p.text_tertiary)
                                                .child("查看 Quiet 正文快照"),
                                        ),
                                )
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.close_popup();
                                    this.open_quiet_versions(id.clone(), cx);
                                    cx.notify();
                                }));
                            menu.push(row, 40.0);
                        }
                    }
                }
                menu.block();
                for (key, icon, label, html) in [
                    ("pop:share:md", IconName::Copy, "复制 Markdown", false),
                    ("pop:share:html", IconName::ClipboardPaste, "复制 HTML", true),
                ] {
                    let hover = self.hover_value(key);
                    let row = menu_item(key, icon, label, None, false, &p, hover, cx).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_popup();
                            if html {
                                this.clip_reader_copy_html(cx);
                            } else {
                                this.clip_reader_copy_markdown(cx);
                            }
                        }),
                    );
                    menu.push(row, menu_metrics::ROW_H);
                }
                menu.block();
                menu.push(
                    menu_section("更多目标（即将支持）", &p),
                    menu_metrics::SECTION_H,
                );
                for (label, icon) in [
                    ("Notion（敬请期待）", IconName::FileImage),
                    ("Readwise（敬请期待）", IconName::BookOpen),
                ] {
                    menu.push(
                        h_flex()
                            .flex_shrink_0()
                            .h(px(menu_metrics::ROW_H))
                            .px(px(menu_metrics::ROW_PAD_X))
                            .gap(px(metrics::SPACE_8))
                            .items_center()
                            .text_size(px(menu_metrics::FONT))
                            .text_color(p.text_tertiary)
                            .child(icon_el(icon, menu_metrics::ICON, alpha_mul(p.text_tertiary, 0.75)))
                            .child(label),
                        menu_metrics::ROW_H,
                    );
                }
            }
        }

        // 窗口根层定位：按触发按钮的全局 X 坐标锚定并夹紧到窗口可见区内，永不被窄中栏裁切
        let sb = if self.space == AppSpace::Clips && self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let insp = self.chrome.inspector_spring.value.max(0.0);
        let desired_x = if self.navigation.popup_anchor_left {
            12.0
        } else if is_reader_menu {
            // 与触发按钮右缘对齐：分享按钮比「···」向左多让 2 个 34px 槽位。
            let controls = crate::platform::caps::topbar_right_inset(14.0);
            let share_offset = if matches!(kind, PopupKind::ReaderShare) {
                68.0
            } else {
                0.0
            };
            self.viewport_w - insp - panel_w - (controls + share_offset)
        } else if is_gallery {
            self.viewport_w - insp - panel_w - 16.0
        } else {
            sb + self.collection.content_w - panel_w - 10.0
        };
        let x = desired_x.clamp(10.0, (self.viewport_w - panel_w - 10.0).max(10.0));

        let card = menu.render(&p);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_popup();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(top_y))
                        .mt(px(frame.translate_y))
                        .opacity(frame.alpha)
                        .child(card),
                ),
        )
    }
}
