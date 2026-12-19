//! 文件夹选择列表（树形缩进 + 勾选态）：素材页与文章信息栏的单行下拉共用。

use super::*;

impl AppView {
    /// 文件夹选择列表：树形缩进 + 勾选态；标签页与文章信息栏的单行下拉共用。
    pub(super) fn render_folder_tree_picker(
        &mut self,
        batch: bool,
        single: bool,
        current: &[String],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.interaction.folder_picker_open {
            return None;
        }
        let p = self.palette;
        // 多选里只要含文章/视频，就按「选一个目标整体归入，或清空为未分类」的同一规则处理；
        // 纯图片多选仍保留既有勾选追加/移除语义。
        let batch_has_articles = batch
            && self
                .collection
                .sel_items
                .iter()
                .any(|i| matches!(i.kind, ItemKind::Article | ItemKind::Video));
        let batch_articles_uncategorized = batch_has_articles
            && self
                .collection
                .sel_items
                .iter()
                .filter(|i| matches!(i.kind, ItemKind::Article | ItemKind::Video))
                .all(|i| i.folders.is_empty());
        let batch_legacy_multi = batch
            && self
                .collection
                .sel_items
                .iter()
                .any(|i| matches!(i.kind, ItemKind::Article | ItemKind::Video) && i.folders.len() > 1);
        // 保留树形层级缩进展示文件夹列表
        let folders = self.collection.folders.clone();
        let mut tree: Vec<(String, String, usize, usize)> = Vec::new();
        fn walk(
            folders: &[Folder],
            parent: Option<&str>,
            depth: usize,
            out: &mut Vec<(String, String, usize, usize)>,
        ) {
            for f in folders.iter().filter(|f| f.parent.as_deref() == parent) {
                out.push((f.id.clone(), f.name.clone(), depth, f.item_count));
                walk(folders, Some(f.id.as_str()), depth + 1, out);
            }
        }
        walk(&folders, None, 0, &mut tree);

        let folder_rows = tree.len();
        let mut picker = v_flex()
            .p(px(metrics::menu::PANEL_PAD))
            .gap(px(metrics::menu::ITEM_GAP))
            .rounded(px(metrics::menu::PANEL_RADIUS))
            // 顺着右侧微灰信息栏同色微沉，与备注 / 来源链接输入框同一色阶；
            // 绝不再贴刺眼纯白亮卡或强投影。
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider);

        if (single && current.len() > 1) || batch_legacy_multi {
            // 旧多归属数据原样保留：先明确提示，等用户亲手选择一个文件夹才整体替换。
            picker = picker.child(
                div()
                    .px(px(metrics::menu::ROW_PAD_X))
                    .py(px(metrics::SPACE_4))
                    .text_size(px(metrics::TEXT_CAPTION))
                    .line_height(relative(1.45))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("原有多个文件夹，选择后将只保留一个")),
            );
        }
        if single || batch_has_articles {
            // 单选 / 多选含文章：可选「未分类」清空文章归属；多选清空只动文章，图片归属不变。
            let key = "pick:folder:__none";
            let hover = self.hover_value(key);
            let checked = if single { current.is_empty() } else { batch_articles_uncategorized };
            picker = picker.child(
                h_flex()
                    .id(key)
                    .flex_shrink_0()
                    .h(px(metrics::menu::ROW_H))
                    .px(px(metrics::menu::ROW_PAD_X))
                    .rounded(px(metrics::menu::ROW_RADIUS))
                    .gap(px(metrics::SPACE_6))
                    .items_center()
                    .bg(if hover > 0.001 {
                        alpha_mul(p.hover, hover)
                    } else {
                        transparent()
                    })
                    .cursor_pointer()
                    .text_size(px(metrics::menu::FONT))
                    .font_weight(if checked {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if checked {
                        p.text
                    } else {
                        mix(p.text_secondary, p.text, hover)
                    })
                    .child(icon_el(IconName::Folder, metrics::ICON_ROW, p.text_tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_ellipsis()
                            .child(crate::i18n::t("未分类")),
                    )
                    .when(checked, |d| {
                        d.child(icon_el(IconName::Check, metrics::ICON_ROW, p.accent))
                    })
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if single {
                            this.set_article_folder(None, cx);
                        } else {
                            this.batch_clear_article_folders(cx);
                        }
                        if single || batch_has_articles {
                            this.interaction.folder_picker_open = false;
                        }
                        cx.notify();
                    })),
            );
        }
        if tree.is_empty() {
            picker = picker.child(
                div()
                    .px(px(metrics::menu::ROW_PAD_X))
                    .py(px(metrics::SPACE_6))
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("暂无文件夹，可在左侧栏新建")),
            );
        } else {
            let mut list = v_flex()
                .id("pick-folder-scroll")
                .gap(px(metrics::menu::ITEM_GAP));
            for (fid, name, depth, count) in tree {
                let key = format!("pick:folder:{fid}");
                let hover = self.hover_value(&key);
                let checked = current.contains(&fid);
                let tint = crate::folder_tint_for(&folders, &fid);
                let p2 = self.palette;
                let pad_left = metrics::menu::ROW_PAD_X + depth as f32 * 14.0;
                list = list.child(
                    h_flex()
                        .id(key.clone())
                        .flex_shrink_0()
                        .h(px(metrics::menu::ROW_H))
                        .pl(px(pad_left))
                        .pr(px(metrics::menu::ROW_PAD_X))
                        .rounded(px(metrics::menu::ROW_RADIUS))
                        .gap(px(metrics::SPACE_6))
                        .items_center()
                        .bg(if hover > 0.001 {
                            alpha_mul(p2.hover, hover)
                        } else {
                            transparent()
                        })
                        .cursor_pointer()
                        .text_size(px(metrics::menu::FONT))
                        .font_weight(if checked {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if checked {
                            p2.text
                        } else {
                            mix(p2.text_secondary, p2.text, hover)
                        })
                        .child(icon_el(IconName::Folder, metrics::ICON_ROW, tint))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name),
                        )
                        .when(count > 0, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(metrics::TEXT_BADGE))
                                    .text_color(p2.text_tertiary)
                                    .child(fmt_num(count)),
                            )
                        })
                        .child(
                            div()
                                .w(px(metrics::ICON_ROW))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(checked, |d| {
                                    d.child(icon_el(IconName::Check, metrics::ICON_ROW, p2.accent))
                                }),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if single {
                                this.set_article_folder(Some(&fid), cx);
                                this.interaction.folder_picker_open = false;
                            } else if batch {
                                if batch_has_articles {
                                    // 含文章的多选：一键整体归入该文件夹（文章只保留这一个，图片保持追加/移除）。
                                    this.batch_assign_folder(&fid, cx);
                                    this.interaction.folder_picker_open = false;
                                } else {
                                    // 纯图片多选：保持既有勾选追加/移除语义。
                                    this.batch_assign_folder(&fid, cx);
                                }
                            } else {
                                this.toggle_folder(&fid, cx);
                            }
                            cx.notify();
                        })),
                );
            }
            // 短列表不挂滚动；长列表由内层滚动，避免裁切外层圆角与阴影。
            let natural =
                list_natural_height(folder_rows, metrics::menu::ROW_H, metrics::menu::ITEM_GAP);
            picker = picker.child(if natural > 210.0 {
                list.max_h(px(210.)).overflow_y_scrollbar().into_any_element()
            } else {
                list.into_any_element()
            });
        }
        Some(picker.into_any_element())
    }
}
