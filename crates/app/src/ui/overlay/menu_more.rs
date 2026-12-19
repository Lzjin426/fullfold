//! 二级「更多」菜单与详情沉浸模式「更多」菜单。

use super::*;
use crate::PreviewMode;
use crate::ui::menu::menu_item_checked;

impl AppView {
    pub(super) fn build_item_more_context_menu(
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
        let primary = self.collection.items.iter().find(|i| i.id == primary_id).cloned();
        let primary_kind = primary.as_ref().map(|i| i.kind);
        let primary_url = copyable_source_url(
            n,
            primary.as_ref().and_then(|i| i.source_url.as_deref()),
        );
        let sel = self.selection_summary(&sel_ids);
        for block in item_more_menu_plan(&sel, primary_url.as_deref()) {
            panel.block();
            for entry in block {
                match entry {
                    MenuEntry::QuietExport(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:more:quiet";
                        let item = menu_item(key, IconName::Send, label, None, false, &p, self.hover_value(key), cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_context_menu();
                                this.open_quiet_export_dialog(ids.clone(), window, cx);
                            }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::ObsidianExport(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:more:obsidian";
                        let item = crate::ui::menu::menu_item_obsidian(
                            key,
                            label,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            this.open_obsidian_export_dialog(ids.clone(), window, cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenUrl => {
                        let Some(url) = primary_url.clone() else {
                            continue;
                        };
                        let key = "ctx:more:url";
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
                            this.close_context_menu();
                            this.bg.send(Job::OpenUrl(url.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Copy(label) => {
                        let ids = sel_ids.clone();
                        let copy_article = primary_kind == Some(ItemKind::Article) && n == 1;
                        let key = "ctx:more:copy";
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
                            this.close_context_menu();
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
                        let key = "ctx:more:copy-url";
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
                            this.close_context_menu();
                            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                            this.show_notice(crate::i18n::t("已复制链接").into());
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Reveal => {
                        let pid = primary_id.clone();
                        let key = "ctx:more:reveal";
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
                            this.close_context_menu();
                            this.bg.send(Job::RevealInFinder(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenExternal => {
                        let pid = primary_id.clone();
                        let key = "ctx:more:open";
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
                            this.close_context_menu();
                            this.bg.send(Job::OpenExternal(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    _ => {}
                }
            }
        }
    }

    /// 详情沉浸模式「更多」菜单：原顶栏全部能力收进共享菜单壳，按来源/数据可用性出现。
    pub(super) fn build_detail_more_context_menu(
        &mut self,
        panel: &mut MenuPanel,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let source = self.preview_source();
        let Some(index) = self
            .modal
            .overlay
            .as_ref()
            .filter(|ov| ov.mode == PreviewMode::Detail)
            .map(|ov| ov.index)
        else {
            return;
        };
        let total = self.preview_len();
        if total == 0 || index >= total {
            return;
        }
        let item_id = if source == PreviewSource::Gallery {
            self.collection.items.get(index).map(|i| i.id.clone())
        } else {
            None
        };
        let reveal = self.preview_reveal_target(index);
        let actual = self.overlay_is_actual();
        let zoom_text = self.overlay_zoom_text();
        let notes_target = self.media_notes_current_target();
        let notes_label = match &notes_target {
            Some(target) if target.is_video() => crate::i18n::t("视频笔记"),
            _ => crate::i18n::t("图片标注"),
        };
        let inspector_open = !self.chrome.inspector_state.collapsed();

        // 1. 缩放与适应
        panel.block();
        let key = "detail-more:zoom-out";
        let zoom_out = menu_item(
            key,
            IconName::ZoomOut,
            crate::i18n::t("缩小"),
            Some("-"),
            false,
            &p,
            self.hover_value(key),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.overlay_zoom_step(false);
            cx.notify();
        }));
        panel.push(zoom_out, menu_metrics::ROW_H);
        let zoom_info = h_flex()
            .h(px(menu_metrics::ROW_H))
            .px(px(menu_metrics::ROW_PAD_X))
            .gap(px(menu_metrics::ICON_GAP))
            .items_center()
            .text_size(px(menu_metrics::FONT))
            .text_color(p.text_secondary)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(crate::i18n::t("缩放")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.text_tertiary)
                    .child(zoom_text.clone()),
            );
        panel.push(zoom_info, menu_metrics::ROW_H);
        let key = "detail-more:zoom-in";
        let zoom_in = menu_item(
            key,
            IconName::ZoomIn,
            crate::i18n::t("放大"),
            Some("+"),
            false,
            &p,
            self.hover_value(key),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.overlay_zoom_step(true);
            cx.notify();
        }));
        panel.push(zoom_in, menu_metrics::ROW_H);
        let key = "detail-more:fit";
        let fit = menu_item(
            key,
            IconName::Scan,
            crate::i18n::t("适应"),
            Some("0"),
            false,
            &p,
            self.hover_value(key),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.overlay_reset_fit();
            cx.notify();
        }));
        if !actual {
            // 「适应」当前态仅在右侧提示；仍可点击作为幂等重置。
        }
        panel.push(fit, menu_metrics::ROW_H);
        let key = "detail-more:actual";
        let actual_item = menu_item_checked(
            key,
            IconName::ScanSearch,
            "1:1",
            actual,
            &p,
            self.hover_value(key),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.overlay_set_actual();
            cx.notify();
        }));
        panel.push(actual_item, menu_metrics::ROW_H);

        // 2. 文件与辅助能力
        let mut actions: Vec<(&str, IconName, String, Option<String>, bool, u8)> = Vec::new();
        if item_id.is_some() {
            actions.push((
                "detail-more:copy",
                IconName::Copy,
                crate::i18n::t("复制原图").to_string(),
                Some(command_combo_label("item.copy")),
                false,
                0,
            ));
        }
        actions.push((
            "detail-more:compare",
            IconName::AppWindow,
            crate::i18n::t("独立对照窗").to_string(),
            None,
            false,
            1,
        ));
        if item_id.is_some() || reveal.is_some() {
            actions.push((
                "detail-more:reveal",
                IconName::FolderOpen,
                if let Some(id) = &item_id {
                    let _ = id;
                    crate::i18n::t(crate::platform::caps().reveal_in_file_manager_label).to_string()
                } else {
                    crate::i18n::t("定位文件").to_string()
                },
                None,
                false,
                1,
            ));
        }
        if notes_target.is_some() {
            actions.push((
                "detail-more:notes",
                IconName::MessageSquareText,
                notes_label.to_string(),
                None,
                false,
                1,
            ));
        }
        actions.push((
            "detail-more:inspector",
            if inspector_open { IconName::PanelRight } else { IconName::PanelRightClose },
            if inspector_open {
                crate::i18n::t("隐藏检查器").to_string()
            } else {
                crate::i18n::t("显示检查器").to_string()
            },
            Some(command_combo_label("panel.inspector")),
            false,
            1,
        ));
        for (key, icon, label, shortcut, danger, action) in actions {
            let row = menu_item(
                key,
                icon,
                label,
                shortcut.as_deref(),
                danger,
                &p,
                self.hover_value(key),
                cx,
            );
            let row = match action {
                0 => {
                    let Some(id) = item_id.clone() else { continue };
                    row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.bg.send(Job::CopyItems(vec![id.clone()]));
                        cx.notify();
                    }))
                }
                1 => match key {
                    "detail-more:compare" => row.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_context_menu();
                        if let Some(ix) = this.modal.overlay.as_ref().map(|ov| ov.index) {
                            let anchor = crate::ui::compare_window::window_center_global(window);
                            this.open_compare_window_for_preview_source(
                                this.preview_source(),
                                ix,
                                Some(anchor),
                                cx,
                            );
                        }
                        cx.notify();
                    })),
                    "detail-more:reveal" => {
                        let id_opt = item_id.clone();
                        let target_opt = reveal.clone();
                        row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if let Some(id) = &id_opt {
                                this.bg.send(Job::RevealInFinder(id.clone()));
                            } else if let Some(target) = target_opt.clone() {
                                this.reveal_preview_target(target);
                            }
                            cx.notify();
                        }))
                    }
                    "detail-more:notes" => {
                        let target_opt = notes_target.clone();
                        row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if let Some(target) = target_opt.clone() {
                                this.toggle_media_notes_panel(target, cx);
                            }
                            cx.notify();
                        }))
                    }
                    "detail-more:inspector" => row.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.toggle_inspector();
                        cx.notify();
                    })),
                    _ => row,
                },
                _ => row,
            };
            panel.push(row, menu_metrics::ROW_H);
        }

        // 3. 危险操作（仅主图库真实条目；Quiet 只读源不出现）
        if source == PreviewSource::Gallery && item_id.is_some() {
            panel.block();
            let in_trash = self.navigation.nav == NavSel::Trash;
            let key = "detail-more:trash";
            let label = if in_trash {
                crate::i18n::t("彻底删除")
            } else {
                crate::i18n::t("移入回收站")
            };
            let delete_hint = command_combo_label("item.trash");
            let row = menu_item(
                key,
                IconName::Trash,
                label,
                Some(delete_hint.as_str()),
                true,
                &p,
                self.hover_value(key),
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_context_menu();
                this.delete_current_preview_item(cx);
                cx.notify();
            }));
            panel.push(row, menu_metrics::ROW_H);
        }
    }
}
