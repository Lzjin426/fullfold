//! Content popup.

use super::*;

impl AppView {
    pub fn render_root_popup(
        &mut self,
        window: &mut Window,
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
            PopupKind::Filter => super::filter_popup::FILTER_PANEL_W,
            PopupKind::ReaderMore => 248.0,
        };
        let is_reader_menu = matches!(kind, PopupKind::ReaderMore);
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
                self.fill_filter_popup(&mut menu, window, cx, is_gallery);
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
                let origin_url = clip
                    .and_then(|c| c.item.as_ref())
                    .and_then(|item| item.source_url.clone());
                let origin_shortcut = crate::ui::shortcuts::current_combo_label("O");
                for entry in reader_more_entries(origin_url.is_some(), snapshot.is_some()) {
                    let (key, icon, label, shortcut) = match entry {
                        ReaderMoreEntry::OpenOrigin => (
                            "pop:reader:origin",
                            IconName::ExternalLink,
                            "在浏览器打开原网页",
                            Some(origin_shortcut.as_str()),
                        ),
                        ReaderMoreEntry::Snapshot => {
                            ("pop:reader:snapshot", IconName::Globe, "打开离线网页快照", None)
                        }
                        ReaderMoreEntry::CopyMarkdown => {
                            ("pop:reader:copy-md", IconName::Copy, "复制 Markdown", None)
                        }
                        ReaderMoreEntry::CopyHtml => (
                            "pop:reader:copy-html",
                            IconName::ClipboardPaste,
                            "复制 HTML",
                            None,
                        ),
                    };
                    let hover = self.hover_value(key);
                    let row = menu_item(key, icon, label, shortcut, false, &p, hover, cx);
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
                // 分享 / 导出并入「更多」：Quiet 富文本目标 + 已关联时的版本历史。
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
                    // 双向同步关闭时只留单向导出：不出现「已在 Quiet 中 / 解除关联 / 版本历史」。
                    let plan = quiet_more_plan(
                        crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED,
                        linked.is_some(),
                        self.quiet_integration.quiet_cli_missing,
                    );
                    let (title, subtitle) = (plan.title, plan.subtitle);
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
                    // 已关联且双向同步开启：追加 Quiet 版本历史入口（只读快照列表）。
                    if plan.show_versions {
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
            // 与「···」按钮右缘对齐。
            let controls = crate::platform::caps::topbar_right_inset(14.0);
            self.viewport_w - insp - panel_w - controls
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
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    // root_popup 是 root 的兄弟节点：HEX 输入框聚焦后 Esc 不会
                    // 经过根 handle_key，这里必须自己接住并关闭浮层。
                    if ev.keystroke.key.as_str() != "escape" {
                        return;
                    }
                    cx.stop_propagation();
                    this.close_popup();
                    cx.notify();
                }))
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_popup();
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                    this.filter_picker_drag_move(ev, window, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.filter_picker_end_drag(window, cx);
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
