//! Inspector panel.

use super::*;

impl AppView {
    pub fn render_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let width = self.chrome.inspector_spring.value.max(0.0);

        // Quiet 只读仓库：信息栏走专用的图片元信息面板（导入 / 定位到文件管理器）。
        if self.quiet_gallery_active() {
            return self.render_quiet_inspector(window, cx);
        }

        // 图库与剪藏统一：右侧正常分栏（弹性宽度动画），不是悬浮遮挡层。
        let mut outer = v_flex()
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .when(width > 0.5, |d| d.border_l_1().border_color(p.divider))
            .overflow_hidden();

        if width < 0.5 {
            return outer;
        }

        #[cfg(feature = "devtools")]
        {
            outer = outer.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.inspector_panel.clone(),
            ));
        }

        // —— 顶部栏 ——
        // 只保留「信息」标题：开合统一由顶栏 [|] 开关（及 Ctrl/Cmd+I）承担，
        // 右侧仅留 Windows 窗口控制三键的避让留白，不再放圆圈关闭按钮。
        {
            let header_title = if self.collection.selection.len() > 1 {
                crate::i18n::tf("已选 {} 项", &[("0", format!("{}", self.collection.selection.len()))])
            } else {
                crate::i18n::t("信息").to_string()
            };
            outer = outer.child(
                h_flex()
                    .h(px(52.))
                    .px(px(16.))
                    .when(crate::platform::caps().window_controls_on_right, |d| {
                        d.pr(px(crate::platform::caps::topbar_right_inset(16.)))
                    })
                    .flex_shrink_0()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .window_control_area(WindowControlArea::Drag)
                            .text_size(px(metrics::TEXT_TITLE_M))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(relative(metrics::LH_TITLE))
                            .text_color(p.text)
                            .child(header_title),
                    ),
            );
        }

        let mut col = self.inspector_scroll_column();

        // 外部搜索结果单选：只读信息面板（预览 / 元信息 / 来源与标签），不进入内部操作。
        if let Some(col) = self.selected_external_inspector_col(window, cx) {
            outer = outer.child(self.wrap_inspector_column(col));
            return outer;
        }

        if self.collection.selection.is_empty() {
            col = col.child(
                div()
                    .pt(px(40.))
                    .flex()
                    .justify_center()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("选择素材以查看详细信息")),
            );
            outer = outer.child(self.wrap_inspector_column(col));
            return outer;
        }

        // 多选模式（修复旧版回收站多选跌落单选分支显示「加载中…」的 Bug）
        if self.collection.selection.len() > 1 {
            col = col.child(self.render_multi_header(window, cx));
            if self.navigation.nav == NavSel::Trash {
                let ids_restore = self.collection.selection.clone();
                let ids_purge = self.collection.selection.clone();
                for row in wrapped_action_rows(vec![
                    self.insp_action_btn("multi:restore", IconName::RotateCcw, crate::i18n::t("恢复"), false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:restore", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::Restore(ids_restore.clone()));
                            this.show_notice(crate::i18n::t("已恢复选中素材").into());
                            cx.notify();
                        })),
                    self.insp_action_btn("multi:purge", IconName::Trash, crate::i18n::t("彻底删除"), true)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:purge", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_purge_dialog(ids_purge.clone(), cx);
                        })),
                ]) {
                    col = col.child(row);
                }
            } else {
                let ids_copy = self.collection.selection.clone();
                let ids_exp = self.collection.selection.clone();
                let ids_del = self.collection.selection.clone();
                let ids_file = self.collection.selection.clone();
                let ids_arch = self.collection.selection.clone();
                let ids_unarch = self.collection.selection.clone();
                let n_status = self.collection.selection.len();
                let mut actions = vec![
                    self.insp_action_btn("multi:copy", IconName::Copy, crate::i18n::t("复制"), false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:copy", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _cx| {
                            this.bg.send(Job::CopyItems(ids_copy.clone()));
                        })),
                    self.insp_action_btn("multi:exp", IconName::Download, crate::i18n::t("导出"), false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:exp", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.export_items(ids_exp.clone(), cx);
                        })),
                ];
                if self.navigation.nav == NavSel::Inbox {
                    actions.push(
                        self.insp_action_btn("multi:file", IconName::Check, crate::i18n::t("完成整理"), false)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("multi:file", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener({
                                let ids = ids_file.clone();
                                move |this, _: &ClickEvent, _, cx| {
                                    this.set_status_for(
                                        ids.clone(),
                                        ItemStatus::Filed,
                                        crate::i18n::tf("已整理 {n_status} 项", &[("n_status", format!("{}", n_status))]),
                                        cx,
                                    );
                                }
                            })),
                    );
                    actions.push(
                        self.insp_action_btn("multi:archive", IconName::Archive, crate::i18n::t("归档"), false)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("multi:archive", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener({
                                let ids = ids_arch.clone();
                                move |this, _: &ClickEvent, _, cx| {
                                    this.set_status_for(
                                        ids.clone(),
                                        ItemStatus::Archived,
                                        crate::i18n::tf("已归档 {n_status} 项", &[("n_status", format!("{}", n_status))]),
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                if self.navigation.nav == NavSel::Archived {
                    actions.push(
                        self.insp_action_btn(
                            "multi:unarchive",
                            IconName::ArchiveRestore,
                            crate::i18n::t("取消归档"),
                            false,
                        )
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:unarchive", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener({
                            let ids = ids_unarch.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.set_status_for(
                                    ids.clone(),
                                    ItemStatus::Filed,
                                    crate::i18n::tf("已取消归档 {n_status} 项", &[("n_status", format!("{}", n_status))]),
                                    cx,
                                );
                            }
                        })),
                    );
                }
                actions.push(
                    self.insp_action_btn("multi:del", IconName::Trash, crate::i18n::t("删除"), true)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("multi:del", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.request_trash(ids_del.clone(), cx);
                        })),
                );
                for row in wrapped_action_rows(actions) {
                    col = col.child(row);
                }
                col = col
                    .child(self.render_tags_section(true, window, cx))
                    .child(self.render_folders_section(true, window, cx));
            }
            outer = outer.child(self.wrap_inspector_column(col));
            return outer;
        }

        // 单选
        let Some((_, item, exif)) = self.collection.sel_item.clone() else {
            col = col.child(
                div()
                    .pt(px(32.))
                    .flex()
                    .justify_center()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("加载中…")),
            );
            outer = outer.child(self.wrap_inspector_column(col));
            return outer;
        };

        let exif = exif.unwrap_or_default();
        let is_article = item.kind == crate::api::ItemKind::Article;
        let is_image = item.kind == crate::api::ItemKind::Image;
        let is_video = item.kind == crate::api::ItemKind::Video;
        let video_summary = self.collection.items.iter().find(|summary| summary.id == item.id && summary.platform.is_some()).cloned();
        // 文章只有真封面才配预览；没有封面时绝不渲染占位灰框。
        let has_cover = item
            .cover
            .as_deref()
            .map(|cover| !cover.trim().is_empty())
            .unwrap_or(false);
        let preview_visible = show_inspector_preview(self.modal.overlay.as_ref().map(|ov| ov.mode))
            && (!is_article || has_cover);
        let preview_thumb = if preview_visible {
            self.thumb_for(&item.id, 1024)
        } else {
            None
        };
        // 卡片内盒宽高（16px 列内边距 + 1px 边框内）：图片贴满四角时才需要内圆角。
        let preview_img_radius =
            preview_image_radius(item.width, item.height, crate::INSPECTOR_W - 34.0, 182.0);

        // 预览图（详情工作区打开时不重复展示，检查器直接进入色板与元数据）
        let c0 = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let c1 = item.palette.get(2).map(|c| hex_to_hsla(c)).unwrap_or(c0);
        let preview_id = item.id.clone();
        if preview_visible {
            #[allow(unused_mut)]
            let mut preview = div()
                .id("insp:preview")
                .relative()
                .w_full()
                .h(px(184.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(mix(c0, c1, 0.35))
                .border_1()
                .border_color(p.card_border)
                .overflow_hidden()
                .cursor_pointer()
                .children(preview_thumb.map(|path| {
                    // 统一等比缩放进 184 高预览框：竖版封面完整显示，留边由色板渐变兜底。
                    // 有留边时图片不给自身圆角（见 preview_image_radius），避免留边上刻出弧形缺口。
                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded(px(preview_img_radius))
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.library.image_cache)
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if let Some(ix) = this.collection.items.iter().position(|i| i.id == preview_id) {
                        this.open_any(ix, window, cx);
                        cx.notify();
                    }
                }));
            #[cfg(feature = "devtools")]
            {
                preview = preview.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.inspector_preview.clone(),
                ));
            }
            col = col.child(preview);
        }

        // 快捷输出栏：文章没有独立原图文件，视频没有图片原图；
        // 只有图片保留「复制」，图片/视频都保留「定位」与「用默认应用打开」。
        {
            let id_copy = item.id.clone();
            let id_finder = item.id.clone();
            let id_open = item.id.clone();
            let id_export = item.id.clone();
            // 四项在固定面板宽度内本就能一行放下；flex_wrap 兜底极窄动画帧与字体异常。
            let mut actions = h_flex().gap(px(5.)).flex_wrap();
            if is_image {
                actions = actions.child(
                    self.insp_action_btn("insp:act:copy", IconName::Copy, crate::i18n::t("复制"), false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:copy", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.bg.send(Job::CopyItems(vec![id_copy.clone()]));
                        })),
                );
            }
            actions = actions
                .child(
                    self.insp_action_btn("insp:act:finder", IconName::FolderOpen, crate::i18n::t("定位"), false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:finder", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.bg.send(Job::RevealInFinder(id_finder.clone()));
                        })),
                )
                .child(
                    self.insp_action_btn(
                        "insp:act:open",
                        IconName::ExternalLink,
                        if is_video { crate::i18n::t("播放") } else { crate::i18n::t("打开") },
                        false,
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("insp:act:open", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                        this.bg.send(Job::OpenExternal(id_open.clone()));
                    })),
                );
            // 「导出」只是图片原图导出：视频条目绝不出现图片导出钮。
            if is_image {
                actions = actions.child(
                    self.insp_action_btn("insp:act:exp", IconName::Download, crate::i18n::t("导出"), false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:exp", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.export_items(vec![id_export.clone()], cx);
                        })),
                );
            }
            col = col.child(actions);
        }

        // 一体式圆角色带（左键复制 HEX · 右键按此色搜索相似素材）。
        // 这是图库的「按主色筛选」入口，剪藏文章与视频都不显示。
        if is_image && !item.palette.is_empty() {
            let last_swatch = item.palette.len().min(8).saturating_sub(1);
            let mut pal_block = v_flex().gap(px(metrics::SPACE_6)).child(
                h_flex()
                    .w_full()
                    .h(px(22.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .border_1()
                    .border_color(p.card_border)
                    .overflow_hidden()
                    .children(item.palette.iter().take(8).enumerate().map(|(i, hex)| {
                        let key = format!("pal:{hex}");
                        let hover = self.hover_value(&key);
                        let color = hex_to_hsla(hex);
                        let hex_copy = hex.clone();
                        let hex_search = hex.clone();
                        div()
                            .id(key.clone())
                            .flex_1()
                            .h_full()
                            .bg(mix(color, white(), hover * 0.14))
                            .when(i == 0, |d| {
                                d.rounded_l(px(crate::palette::inner_border_radius(
                                    crate::palette::RADIUS_CONTROL,
                                    1.0,
                                )))
                            })
                            .when(i == last_swatch, |d| {
                                d.rounded_r(px(crate::palette::inner_border_radius(
                                    crate::palette::RADIUS_CONTROL,
                                    1.0,
                                )))
                            })
                            .cursor_pointer()
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.backend_copy_color(&hex_copy, cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    // 右键把该主色作为颜色条件芯片加入唯一条件状态；再右键同色取消。
                                    let added = this.navigation.conds.toggle_color(&hex_search);
                                    this.request_query(true);
                                    this.hist_push();
                                    this.show_notice(if added {
                                        crate::i18n::tf("已加入颜色条件 {hex_search}", &[("hex_search", format!("{}", hex_search))])
                                    } else {
                                        crate::i18n::tf("已移除颜色条件 {hex_search}", &[("hex_search", format!("{}", hex_search))])
                                    });
                                    cx.notify();
                                }),
                            )
                    })),
            );
            if let Some((hex, _)) = &self.interaction.clipboard_hint {
                pal_block = pal_block.child(
                    div()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.accent)
                        .child(crate::i18n::tf("已复制色值 {hex}", &[("hex", format!("{}", hex))])),
                );
            } else {
                pal_block = pal_block.child(
                    div()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("左键复制色值 · 右键按该色筛选相似素材")),
                );
            }
            #[cfg(feature = "devtools")]
            {
                pal_block = pal_block.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.inspector_palette.clone(),
                ));
            }
            col = col.child(pal_block);
        }

        // 标题（点击就地编辑）
        {
            let title_block = if matches!(
                self.interaction.editing.as_ref().map(|e| e.field),
                Some(EditField::Title)
            ) {
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .children(self.interaction.editing.as_ref().and_then(|ed| match &ed.input {
                        EditInput::Single(st) => Some(Input::new(st)),
                        _ => None,
                    }))
                    .into_any_element()
            } else {
                let title = item.title.clone();
                div()
                    .id("edit-title")
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(metrics::TEXT_TITLE_L))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(metrics::LH_TITLE))
                    .text_color(p.text)
                    .cursor_text()
                    .child(title)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.begin_edit(EditField::Title, window, cx);
                    }))
                    .into_any_element()
            };

            col = col.child(
                h_flex()
                    .gap(px(8.))
                    .items_start()
                    .child(title_block),
            );
        }

        // 多行备注（Enter 换行，Cmd/Ctrl+Enter 或失焦保存）
        {
            let mut note_sec =
                v_flex().gap(px(metrics::SPACE_6)).child(section_label(crate::i18n::t("备注"), &p));
            if matches!(self.interaction.editing.as_ref().map(|e| e.field), Some(EditField::Note)) {
                if let Some(ed) = &self.interaction.editing {
                    if let EditInput::Multi(ta) = &ed.input {
                        note_sec = note_sec.child(Textarea::new(ta)).child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::tf(
                                    "回车换行 · {k} 或点外部保存",
                                    &[("k", crate::ui::shortcuts::fixed_chord_label("mod+enter"))],
                                )),
                        );
                    }
                }
            } else {
                let is_empty = item.note.is_empty();
                let note_text = if is_empty {
                    crate::i18n::t("点击添加多行备注…").to_string()
                } else {
                    item.note.clone()
                };
                note_sec = note_sec.child(
                    div()
                        .id("edit-note")
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.subtle)
                        .text_size(px(metrics::TEXT_BODY))
                        .line_height(relative(metrics::LH_BODY))
                        .text_color(if is_empty {
                            p.text_tertiary
                        } else {
                            p.text_secondary
                        })
                        .cursor_text()
                        .child(note_text)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.begin_edit(EditField::Note, window, cx);
                        })),
                );
            }
            col = col.child(note_sec);
        }

        // 来源链接（支持原地编辑 + 一键在浏览器打开）
        {
            let mut url_sec =
                v_flex().gap(px(metrics::SPACE_6)).child(section_label(crate::i18n::t("来源链接"), &p));
            if matches!(
                self.interaction.editing.as_ref().map(|e| e.field),
                Some(EditField::SourceUrl)
            ) {
                if let Some(ed) = &self.interaction.editing {
                    if let EditInput::Single(st) = &ed.input {
                        url_sec = url_sec.child(Input::new(st));
                    }
                }
            } else {
                let url_opt = item.source_url.clone().filter(|u| !u.trim().is_empty());
                let open_hover = self.hover_value("insp:url-open");
                url_sec = url_sec.child(
                    h_flex()
                        .w_full()
                        .min_h(px(metrics::CONTROL_STD))
                        .px(px(10.))
                        .py(px(5.))
                        .gap(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.subtle)
                        .items_center()
                        .child(
                            div()
                                .id("edit-url")
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(metrics::TEXT_BODY))
                                .text_color(if url_opt.is_some() {
                                    p.accent
                                } else {
                                    p.text_tertiary
                                })
                                .text_ellipsis()
                                .cursor_text()
                                .child(
                                    url_opt
                                        .clone()
                                        .unwrap_or_else(|| crate::i18n::t("点击添加网页来源链接…").into()),
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.begin_edit(EditField::SourceUrl, window, cx);
                                })),
                        )
                        .children(url_opt.map(|u| {
                            div()
                                .id("insp:url-open")
                                .w(px(24.))
                                .h(px(24.))
                                .rounded(px(crate::palette::RADIUS_CONTROL))
                                .bg(alpha_mul(p.hover, open_hover))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icon_el(
                                    IconName::ExternalLink,
                                    metrics::ICON_ROW,
                                    p.accent,
                                ))
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "insp:url-open",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(move |_, _, _| {
                                    open_url_in_browser(&u);
                                })
                        })),
                );
            }
            col = col.child(url_sec);
        }

        // 标签 & 文件夹（点主体跳转视图，点 × 移除归属）
        col = col.child(self.render_tags_section(false, window, cx));
        col = col.child(self.render_folders_section(false, window, cx));

        // 详细信息卡片（文章 / 视频 / 图片 各自一套字段，互不串味）
        if item.kind == crate::api::ItemKind::Article {
            let mut info_card = v_flex()
                .w_full()
                .p(px(12.))
                .gap(px(metrics::SPACE_8))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.card_border)
                .child(self.detail_row(crate::i18n::t("类型"), crate::i18n::t("网页文章").into()))
                .child(self.detail_row(
                    crate::i18n::t("状态"),
                    if item.read {
                        crate::i18n::t("已读").into()
                    } else {
                        crate::i18n::t("未读").into()
                    },
                ));
            if let Some(author) = item.author.as_deref().filter(|s| !s.trim().is_empty()) {
                info_card = info_card.child(self.detail_row(crate::i18n::t("作者"), author.to_string()));
            }
            if let Some(date) = item.published_at.as_deref().filter(|s| !s.trim().is_empty()) {
                info_card = info_card.child(self.detail_row(crate::i18n::t("发布于"), date.to_string()));
            }
            if item.reading_min > 0 {
                info_card = info_card.child(self.detail_row(crate::i18n::t("阅读时长"), crate::i18n::tf("{} 分钟", &[("0", format!("{}", item.reading_min))])));
            }
            info_card = info_card
                .child(self.detail_row(crate::i18n::t("划词标注"), crate::i18n::tf("{} 条", &[("0", format!("{}", item.highlights.len()))])))
                .child(self.detail_row(crate::i18n::t("正文大小"), fmt_size(item.bytes)))
                .child(self.detail_row(crate::i18n::t("添加于"), fmt_datetime_cn(item.added_at)));
            if !item.failed_images.is_empty() {
                info_card = info_card.child(self.detail_row(
                    crate::i18n::t("未保存的图片"),
                    crate::i18n::tf("{} 张", &[("0", format!("{}", item.failed_images.len()))]),
                ));
            }
            col = col.child(
                v_flex()
                    .mt(px(metrics::SPACE_4))
                    .gap(px(metrics::SPACE_8))
                    .child(section_label(crate::i18n::t("文章信息"), &p))
                    .child(info_card),
            );
            if let Some(video) = video_summary {
                let id = item.id.clone();
                let ready = video.video_ready;
                col = col.child(self.render_video_info_section(&item, &p, ready));
                col = col.child(
                    self.insp_action_btn("insp:video-action", IconName::Video, if ready { crate::i18n::t("播放视频") } else { crate::i18n::t("下载视频") }, false)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if ready { this.bg.send(Job::OpenVideo(id.clone())); }
                            else { this.start_video_download(id.clone(), cx); }
                        })),
                );
            }
        } else if is_video {
            col = col.child(self.render_video_info_section(&item, &p, item.bytes > 0));
        } else {
            let mut info_card = v_flex()
                .w_full()
                .p(px(12.))
                .gap(px(metrics::SPACE_8))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.card_border)
                .child(self.detail_row(crate::i18n::t("类型"), item.ext.to_uppercase()));
            // 图片也可能带作者（Unsplash/小红书等）：非空才占一行，空白不浪费高度。
            if let Some(author) = image_author(item.author.as_deref()) {
                info_card = info_card.child(self.detail_row(crate::i18n::t("作者"), author.to_string()));
            }
            info_card = info_card
                .child(self.detail_row(crate::i18n::t("尺寸"), format!("{} × {}", item.width, item.height)))
                .child(self.detail_row(crate::i18n::t("大小"), fmt_size(item.bytes)))
                .child(self.detail_row(crate::i18n::t("文件名"), item.original_filename.clone()))
                .child(self.detail_row(crate::i18n::t("添加于"), fmt_datetime_cn(item.added_at)));
            if let Some(path) = &item.source_path {
                info_card = info_card.child(self.detail_row(crate::i18n::t("原路径"), path.clone()));
            }
            col = col.child(
                v_flex()
                    .mt(px(metrics::SPACE_4))
                    .gap(px(metrics::SPACE_8))
                    .child(section_label(crate::i18n::t("详细信息"), &p))
                    .child(info_card),
            );

            // EXIF 折叠（仅图片且至少有一个字段时显示；全空整段隐藏，不留占位与大空隙）
            if exif_has_any(&exif) {
                let key = "insp:exif";
                let hover = self.hover_value(key);
                let open = self.interaction.exif_open;
                let mut exif_sec = v_flex().gap(px(metrics::SPACE_8)).child(
                    h_flex()
                        .id(key)
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(alpha_mul(p.hover, hover))
                        .gap(px(6.))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .child(section_label(crate::i18n::t("EXIF 拍摄参数"), &p))
                        .child(icon_el(
                            if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            metrics::ICON_ROW,
                            mix(p.text_tertiary, p.text_secondary, hover),
                        ))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:exif", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.interaction.exif_open = !this.interaction.exif_open;
                            cx.notify();
                        })),
                );
                if open {
                    let mut card = v_flex()
                        .w_full()
                        .p(px(12.))
                        .gap(px(metrics::SPACE_8))
                        .rounded(px(crate::palette::RADIUS_CARD))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.card_border);
                    if let Some(v) = &exif.camera {
                        card = card.child(self.detail_row(crate::i18n::t("相机"), v.clone()));
                    }
                    if let Some(v) = &exif.lens {
                        card = card.child(self.detail_row(crate::i18n::t("镜头"), v.clone()));
                    }
                    if let Some(v) = &exif.taken_at {
                        card = card.child(self.detail_row(crate::i18n::t("拍摄于"), v.clone()));
                    }
                    if let Some(v) = exif.iso {
                        card = card.child(self.detail_row("ISO", v.to_string()));
                    }
                    if let Some(v) = &exif.aperture {
                        card = card.child(self.detail_row(crate::i18n::t("光圈"), v.clone()));
                    }
                    if let Some(v) = &exif.shutter {
                        card = card.child(self.detail_row(crate::i18n::t("快门"), v.clone()));
                    }
                    if let Some(v) = &exif.focal {
                        card = card.child(self.detail_row(crate::i18n::t("焦距"), v.clone()));
                    }
                    exif_sec = exif_sec.child(card);
                }
                col = col.child(exif_sec);
            }
        }

        outer = outer.child(self.wrap_inspector_column(col));
        let _ = window;
        outer
    }
}
