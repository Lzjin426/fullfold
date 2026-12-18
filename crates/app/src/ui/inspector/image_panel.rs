//! 图库真实图片（单选）与多选信息栏 v9 布局辅助：
//! - 顶栏快捷图标按钮（单选：定位 / 打开详情 / 更多操作；多选：取消多选）
//! - 滚动区上方固定操作栏（复制 / 导出 / 删除；回收站为恢复 / 彻底删除）
//! - 单选真实图片内容顺序：预览图 → 标题与作者 → 色带 → 文件夹 / 标签 / 备注 → 评分与出处 → 图片详情（含来源链接）→ EXIF

use super::*;
use crate::api::Item;
use crate::state::external_search::selection_has_external_ids;
use crate::{ContextMenu, ContextMenuKind};

impl AppView {
    /// 信息栏顶栏右侧紧凑图标按钮（26×26，与共享 hover 视觉一致）。
    pub(super) fn inspector_header_icon_btn(
        &self,
        key: &'static str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        div()
            .id(key)
            .w(px(26.))
            .h(px(26.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, hover))
            .child(icon_el(
                icon,
                14.5,
                mix(p.text_secondary, p.text, hover),
            ))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 滚动区上方固定操作条：单选真实图片（复制 / 导出 / 删除；回收站为恢复 / 彻底删除）。
    pub(super) fn render_pinned_image_actions(
        &self,
        item_id: ItemId,
        in_trash: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = h_flex().px(px(16.)).pb(px(12.)).gap(px(6.)).flex_shrink_0();
        if in_trash {
            let id_restore = item_id.clone();
            let id_purge = item_id;
            row = row
                .child(
                    self.insp_action_btn("insp:act:restore", IconName::RotateCcw, crate::i18n::t("恢复"), false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:restore", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::Restore(vec![id_restore.clone()]));
                            this.show_notice(crate::i18n::t("已恢复选中素材").into());
                            cx.notify();
                        })),
                )
                .child(
                    self.insp_action_btn("insp:act:purge", IconName::Trash, crate::i18n::t("彻底删除"), true)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:act:purge", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_purge_dialog(vec![id_purge.clone()], cx);
                        })),
                );
            return row;
        }
        let id_copy = item_id.clone();
        let id_exp = item_id.clone();
        let id_del = item_id;
        row.child(
            self.insp_action_btn("insp:act:copy", IconName::Copy, crate::i18n::t("复制"), false)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("insp:act:copy", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                    this.bg.send(Job::CopyItems(vec![id_copy.clone()]));
                })),
        )
        .child(
            self.insp_action_btn("insp:act:exp", IconName::Download, crate::i18n::t("导出"), false)
                .relative()
                .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "insp:act:exp".into()))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("insp:act:exp", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let pos = ev.position();
                    this.open_image_export_popover(vec![id_exp.clone()], (pos.x.into(), pos.y.into()), Some("insp:act:exp"), cx);
                })),
        )
        .child(
            self.insp_action_btn("insp:act:del", IconName::Trash, crate::i18n::t("删除"), true)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("insp:act:del", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.request_trash(vec![id_del.clone()], cx);
                })),
        )
    }

    /// 滚动区上方固定操作条：多选批量操作（带跨库/外部条目拦截）。
    pub(super) fn render_pinned_multi_actions(&self, cx: &mut Context<Self>) -> Div {
        let mut wrap = v_flex().px(px(16.)).pb(px(12.)).gap(px(6.)).flex_shrink_0();
        let ids = self.collection.selection.clone();
        if self.navigation.nav == NavSel::Trash {
            let ids_restore = ids.clone();
            let ids_purge = ids;
            for row in wrapped_action_rows(vec![
                self.insp_action_btn("multi:restore", IconName::RotateCcw, crate::i18n::t("恢复"), false)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("multi:restore", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !ids_restore.is_empty() && !selection_has_external_ids(&ids_restore) {
                            this.bg.send(Job::Restore(ids_restore.clone()));
                            this.show_notice(crate::i18n::t("已恢复选中素材").into());
                            cx.notify();
                        }
                    })),
                self.insp_action_btn("multi:purge", IconName::Trash, crate::i18n::t("彻底删除"), true)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("multi:purge", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !ids_purge.is_empty() && !selection_has_external_ids(&ids_purge) {
                            this.open_confirm_purge_dialog(ids_purge.clone(), cx);
                        }
                    })),
            ]) {
                wrap = wrap.child(row);
            }
            return wrap;
        }
        let ids_copy = ids.clone();
        let ids_exp = ids.clone();
        let ids_del = ids.clone();
        let ids_file = ids.clone();
        let ids_arch = ids.clone();
        let ids_unarch = ids;
        let n_status = self.collection.selection.len();
        let mut actions = vec![
            self.insp_action_btn("multi:copy", IconName::Copy, crate::i18n::t("复制"), false)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("multi:copy", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _cx| {
                    if !ids_copy.is_empty() && !selection_has_external_ids(&ids_copy) {
                        this.bg.send(Job::CopyItems(ids_copy.clone()));
                    }
                })),
            self.insp_action_btn("multi:exp", IconName::Download, crate::i18n::t("导出"), false)
                .relative()
                .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "multi:exp".into()))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("multi:exp", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let pos = ev.position();
                    this.open_image_export_popover(ids_exp.clone(), (pos.x.into(), pos.y.into()), Some("multi:exp"), cx);
                })),
        ];
        if self.navigation.nav == NavSel::Inbox {
            actions.push(
                self.insp_action_btn("multi:file", IconName::Check, crate::i18n::t("完成整理"), false)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("multi:file", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !selection_has_external_ids(&ids_file) {
                            this.set_status_for(
                                ids_file.clone(),
                                ItemStatus::Filed,
                                crate::i18n::tf("已整理 {n_status} 项", &[("n_status", format!("{n_status}"))]),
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
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !selection_has_external_ids(&ids_arch) {
                            this.set_status_for(
                                ids_arch.clone(),
                                ItemStatus::Archived,
                                crate::i18n::tf("已归档 {n_status} 项", &[("n_status", format!("{n_status}"))]),
                                cx,
                            );
                        }
                    })),
            );
        }
        if self.navigation.nav == NavSel::Archived {
            actions.push(
                self.insp_action_btn("multi:unarchive", IconName::ArchiveRestore, crate::i18n::t("取消归档"), false)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("multi:unarchive", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !selection_has_external_ids(&ids_unarch) {
                            this.set_status_for(
                                ids_unarch.clone(),
                                ItemStatus::Filed,
                                crate::i18n::tf("已取消归档 {n_status} 项", &[("n_status", format!("{n_status}"))]),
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
            wrap = wrap.child(row);
        }
        wrap
    }

    /// 打开单选图片顶栏「更多操作」菜单（复用现有 `ContextMenuKind::Item`）。
    pub(super) fn render_single_image_header_tools(
        &self,
        item_id: ItemId,
        in_trash: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut tools = h_flex().gap(px(2.)).items_center().flex_shrink_0();
        if !in_trash {
            let id_reveal = item_id.clone();
            let id_detail = item_id.clone();
            tools = tools
                .child(
                    self.inspector_header_icon_btn("insp:hdr:reveal", IconName::FolderOpen, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.bg.send(Job::RevealInFinder(id_reveal.clone()));
                        })),
                )
                .child(
                    self.inspector_header_icon_btn("insp:hdr:detail", IconName::Expand, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(ix) = this.collection.items.iter().position(|i| i.id == id_detail) {
                                this.open_detail(ix, cx);
                                cx.notify();
                            }
                        })),
                );
        }
        let id_more = item_id;
        tools.child(
            self.inspector_header_icon_btn("insp:hdr:more", IconName::Ellipsis, cx)
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let pos = ev.position();
                    this.show_context_menu(ContextMenu {
                        kind: ContextMenuKind::Item(id_more.clone()),
                        pos,
                    });
                    cx.notify();
                })),
        )
    }

    /// 单选真实图片内容区（按 v9 `#gallery` 顺序：预览 → 标题/作者 → 色板 → 文件夹/标签/备注 → 图片详情 → EXIF）。
    pub(super) fn append_single_image_v9_sections(
        &mut self,
        mut col: Stateful<Div>,
        item: &Item,
        exif: &Exif,
        preview_visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;

        // 1. 预览图（点击直接空格快看；右下角悬停显露快看徽标）
        if preview_visible {
            let preview_thumb = self.thumb_for(&item.id, 1024);
            let preview_img_radius =
                preview_image_radius(item.width, item.height, crate::INSPECTOR_W - 34.0, 182.0);
            let c0 = item.palette.first().map(|c| hex_to_hsla(c)).unwrap_or(p.subtle);
            let c1 = item.palette.get(2).map(|c| hex_to_hsla(c)).unwrap_or(c0);
            let preview_id = item.id.clone();
            let preview_hover = self.hover_value("insp:preview");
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
                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded(px(preview_img_radius))
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.library.image_cache)
                }))
                .when(preview_hover > 0.02, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(8.))
                            .right(px(8.))
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(7.))
                            .bg(p.badge)
                            .opacity(preview_hover.min(1.0) * 0.92)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(IconName::Expand, 13., hsla(0., 0., 1., 0.96))),
                    )
                })
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("insp:preview", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if let Some(ix) = this.collection.items.iter().position(|i| i.id == preview_id) {
                        if this.space == crate::AppSpace::Gallery {
                            this.open_quicklook_from_gallery(ix, window, cx);
                        } else {
                            this.open_any(ix, window, cx);
                        }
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

        // 2. 标题（点击就地编辑）+ 作者副标题（非空才显示）
        let title_block = if matches!(
            self.interaction.editing.as_ref().map(|e| e.field),
            Some(EditField::Title)
        ) {
            div()
                .w_full()
                .min_w(px(0.))
                .children(self.interaction.editing.as_ref().and_then(|ed| match &ed.input {
                    EditInput::Single(st) => Some(Input::new(st)),
                    _ => None,
                }))
                .into_any_element()
        } else {
            let title_hover = self.hover_value("edit-title");
            h_flex()
                .id("edit-title")
                .w_full()
                .min_w(px(0.))
                .items_start()
                .justify_between()
                .gap(px(6.))
                .cursor_text()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(15.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.45))
                        .text_color(p.text)
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .pt(px(4.))
                        .flex_shrink_0()
                        .opacity(0.28 + 0.72 * title_hover)
                        .child(icon_el(IconName::Pencil, 12.5, p.text_tertiary)),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("edit-title", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.begin_edit(EditField::Title, window, cx);
                }))
                .into_any_element()
        };
        let mut head_meta = v_flex().mt(px(4.)).gap(px(3.)).child(title_block);
        if let Some(author) = image_author(item.author.as_deref()) {
            head_meta = head_meta.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(author.to_string()),
            );
        }
        col = col.child(head_meta);

        // 3. 色板（紧随标题/作者；默认干净紧凑，悬停或刚复制时显露提示）
        if !item.palette.is_empty() {
            let last_swatch = item.palette.len().min(8).saturating_sub(1);
            let strip_hover = self.hover_value("insp:pal-strip") > 0.02;
            let mut pal_block = v_flex()
                .id("insp:pal-strip")
                .gap(px(metrics::SPACE_4))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("insp:pal-strip", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .w_full()
                        .h(px(18.))
                        .rounded(px(5.))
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
                                    d.rounded_l(px(crate::palette::inner_border_radius(5.0, 1.0)))
                                })
                                .when(i == last_swatch, |d| {
                                    d.rounded_r(px(crate::palette::inner_border_radius(5.0, 1.0)))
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
                                        let added = this.navigation.conds.toggle_color(&hex_search);
                                        this.request_query(true);
                                        this.hist_push();
                                        this.show_notice(if added {
                                            crate::i18n::tf("已加入颜色条件 {hex_search}", &[("hex_search", format!("{hex_search}"))])
                                        } else {
                                            crate::i18n::tf("已移除颜色条件 {hex_search}", &[("hex_search", format!("{hex_search}"))])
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
                        .child(crate::i18n::tf("已复制色值 {hex}", &[("hex", format!("{hex}"))])),
                );
            } else if strip_hover {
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

        // 4. 归属与备注（上细线分隔：文件夹 → 标签 → 备注）
        let note_sec = self.render_note_section(item, cx);
        let facts = v_flex()
            .pt(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .gap(px(metrics::SPACE_12))
            .child(self.render_folders_section(false, window, cx))
            .child(self.render_tags_section(false, window, cx))
            .child(note_sec);
        col = col.child(facts);

        // 4b. 星级评分与剪藏出处（仅图库图片；两者都无内容时不占位）
        if self.rating_selection().is_some() || !item.sources.is_empty() {
            col = col.child(self.render_inspector_meta_extras(item, cx));
        }

        // 5. 图片详情（上细线分隔：尺寸 / 格式 / 大小 / 文件名 / 添加于 / 原路径 / 来源）
        let mut meta_rows = v_flex()
            .gap(px(metrics::SPACE_8))
            .child(self.detail_row(crate::i18n::t("尺寸"), format!("{} × {}", item.width, item.height)))
            .child(self.detail_row(crate::i18n::t("格式"), item.ext.to_uppercase()))
            .child(self.detail_row(crate::i18n::t("大小"), fmt_size(item.bytes)))
            .child(self.detail_row(crate::i18n::t("文件名"), item.original_filename.clone()))
            .child(self.detail_row(crate::i18n::t("添加于"), fmt_datetime_cn(item.added_at)));
        if let Some(path) = &item.source_path {
            meta_rows = meta_rows.child(self.detail_row(crate::i18n::t("原路径"), path.clone()));
        }
        meta_rows = meta_rows.child(self.render_source_url_row(item, cx));
        col = col.child(
            v_flex()
                .pt(px(12.))
                .border_t_1()
                .border_color(p.divider)
                .gap(px(metrics::SPACE_8))
                .child(section_label(crate::i18n::t("详细信息"), &p))
                .child(meta_rows),
        );

        // 6. EXIF 折叠（全空隐藏）
        if let Some(exif_sec) = self.render_exif_section(exif, cx) {
            col = col.child(exif_sec);
        }
        col
    }

    /// 紧凑行内来源链接（原地编辑 + 浏览器打开），嵌入图片详情。
    fn render_source_url_row(&mut self, item: &Item, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        if matches!(
            self.interaction.editing.as_ref().map(|e| e.field),
            Some(EditField::SourceUrl)
        ) {
            let input = self.interaction.editing.as_ref().and_then(|ed| match &ed.input {
                EditInput::Single(st) => Some(Input::new(st)),
                _ => None,
            });
            return h_flex()
                .gap(px(8.))
                .items_center()
                .child(
                    div()
                        .w(px(76.))
                        .flex_shrink_0()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("来源")),
                )
                .child(div().flex_1().min_w(px(0.)).children(input));
        }
        let url_opt = item.source_url.clone().filter(|u| !u.trim().is_empty());
        let open_hover = self.hover_value("insp:url-open");
        h_flex()
            .gap(px(8.))
            .items_center()
            .child(
                div()
                    .w(px(76.))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("来源")),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(4.))
                    .items_center()
                    .child(
                        div()
                            .id("edit-url")
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(metrics::TEXT_BODY))
                            .text_color(if url_opt.is_some() { p.accent } else { p.text_tertiary })
                            .overflow_hidden()
                            .whitespace_nowrap()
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
                            .w(px(22.))
                            .h(px(22.))
                            .flex_shrink_0()
                            .rounded(px(6.))
                            .bg(alpha_mul(p.hover, open_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::ExternalLink, 12.5, p.accent))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("insp:url-open", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(move |_, _, _| {
                                open_url_in_browser(&u);
                            })
                    })),
            )
    }

    pub(super) fn render_note_section(&mut self, item: &Item, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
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
                    .text_color(if is_empty { p.text_tertiary } else { p.text_secondary })
                    .cursor_text()
                    .child(note_text)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.begin_edit(EditField::Note, window, cx);
                    })),
            );
        }
        note_sec
    }

    pub(super) fn render_exif_section(&mut self, exif: &Exif, cx: &mut Context<Self>) -> Option<Div> {
        if !exif_has_any(exif) {
            return None;
        }
        let p = self.palette;
        let key = "insp:exif";
        let hover = self.hover_value(key);
        let open = self.interaction.exif_open;
        let mut exif_sec = v_flex().gap(px(metrics::SPACE_8)).child(
            h_flex()
                .id(key)
                .h(px(28.))
                .px(px(4.))
                .rounded(px(crate::palette::RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, hover))
                .gap(px(6.))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .child(section_label(crate::i18n::t("EXIF 拍摄参数"), &p))
                .child(icon_el(
                    if open { IconName::ChevronDown } else { IconName::ChevronRight },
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
        Some(exif_sec)
    }
}
