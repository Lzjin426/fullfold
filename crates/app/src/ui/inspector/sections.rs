//! Inspector sections.

use super::*;

impl AppView {
    pub(super) fn inspector_scroll_column(&self) -> Stateful<Div> {
        let p = self.palette;
        v_flex()
            .id("insp-scroll")
            .track_focus(&self.inspector_focus)
            .focus(move |style| style.border_1().border_color(p.accent))
            .px(px(16.))
            .pb(px(20.))
            .gap(px(metrics::SPACE_12))
            .flex_none()
            .min_h_full()
            .w_full()
    }

    pub(super) fn wrap_inspector_column(&self, column: Stateful<Div>) -> Div {
        crate::ui::shared::keyboard_scroll::keyboard_scroll_column("inspector-scroll", &self.inspector_focus_scroll, column)
    }

    pub(super) fn detail_row(&self, label: &str, value: String) -> Div {
        let p = self.palette;
        h_flex()
            .gap(px(8.))
            .items_start()
            .child(
                div()
                    .w(px(76.))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(label.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text_secondary)
                    .text_ellipsis()
                    .child(value),
            )
    }

    pub(super) fn render_multi_header(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let preview_items: Vec<(String, Hsla)> = self
            .collection.sel_items
            .iter()
            .take(4)
            .map(|item| {
                let color = item
                    .palette
                    .first()
                    .map(|c| hex_to_hsla(c))
                    .unwrap_or(p.subtle);
                (item.id.clone(), color)
            })
            .collect();
        let total_bytes: u64 = self.collection.sel_items.iter().map(|i| i.bytes).sum();

        let count = preview_items.len();
        let card_size = 64.0f32;
        let step_x = if count >= 4 { 26.0f32 } else { 32.0f32 };
        let pile_w = if count == 0 {
            0.0
        } else {
            card_size + (count - 1) as f32 * step_x
        };
        let mut thumbs = div().relative().h(px(76.)).w(px(pile_w));
        for (i, (id, color)) in preview_items.into_iter().enumerate() {
            let thumb = self.thumb_for(&id, 512);
            let has_thumb = thumb.is_some();
            let offset_y = if i % 2 == 0 { 6.0 } else { 2.0 };
            thumbs = thumbs.child(
                div()
                    .absolute()
                    .left(px(i as f32 * step_x))
                    .top(px(offset_y))
                    .w(px(card_size))
                    .h(px(card_size))
                    .rounded(px(10.))
                    // 有图时不再垫占位底色，避免圆角边缘透出一圈颜色。
                    .when(!has_thumb, |d| d.bg(color))
                    .border_2()
                    .border_color(if p.is_dark {
                        crate::palette::with_alpha(0x4A4C51, 1.0)
                    } else {
                        white()
                    })
                    .shadow(pill_shadow(p.is_dark))
                    .overflow_hidden()
                    .children(thumb.map(|path| {
                        crate::ui::widgets::asset_img(path.as_path())
                            .size_full()
                            .rounded(px(crate::palette::inner_border_radius(10.0, 2.0)))
                            .object_fit(ObjectFit::Cover)
                            .image_cache(&self.library.image_cache)
                    })),
            );
        }

        v_flex()
            .w_full()
            .py(px(6.))
            .gap(px(metrics::SPACE_8))
            .items_center()
            .child(thumbs)
            .child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::tf("共 {} 项 · 总大小 {}", &[("0", format!("{}", self.collection.selection.len())), ("1", format!("{}", fmt_size(total_bytes)))])),
            )
            .child(
                div()
                    .id("insp:view-selected")
                    .px(px(8.))
                    .h(px(24.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, self.hover_value("insp:view-selected")))
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.accent)
                    .child(crate::i18n::tf(
                        "查看已选 {} 张",
                        &[("0", self.collection.selection.len().to_string())],
                    ))
                    .child(icon_el(IconName::ChevronRight, 12., p.accent))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("insp:view-selected", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        let pos = ev.position();
                        this.open_selection_list_popover(false, (pos.x.into(), pos.y.into()), cx);
                    })),
            )
    }

    pub(super) fn render_tags_section(
        &mut self,
        batch: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let edit_h = self.hover_value("insp:tags:edit");
        let mut sec = v_flex().gap(px(metrics::SPACE_8)).child(
            h_flex()
                .justify_between()
                .items_center()
                .child(section_label(crate::i18n::t("标签"), &p))
                .child(
                    div()
                        .id("insp:tags:edit")
                        .px(px(6.))
                        .h(px(20.))
                        .rounded(px(crate::palette::RADIUS_CHIP))
                        .bg(alpha_mul(p.hover, edit_h))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .text_color(mix(p.text_tertiary, p.accent, edit_h))
                        .child(crate::i18n::t("编辑标签"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("insp:tags:edit", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            let pos = ev.position();
                            this.open_tag_popover(batch, false, (pos.x.into(), pos.y.into()), window, cx);
                        })),
                ),
        );

        let mut current: Vec<String> = Vec::new();
        if batch {
            if let Some(first) = self.collection.sel_items.first() {
                for t in &first.tags {
                    if self.collection.sel_items.iter().all(|i| i.tags.contains(t)) {
                        current.push(t.clone());
                    }
                }
            }
        } else if let Some((_, item, _)) = &self.collection.sel_item {
            current = item.tags.clone();
        }

        let mut row = h_flex().gap(px(6.)).flex_wrap().items_center();
        if current.is_empty() {
            let any_has_tag = batch && self.collection.sel_items.iter().any(|i| !i.tags.is_empty());
            row = row.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(empty_tags_label(batch, any_has_tag)),
            );
        }
        for tag in &current {
            let tag_jump = tag.clone();
            let tag_rm = tag.clone();
            let key = format!("pill:tag:{tag}");
            let rm_key = format!("pill:tag:rm:{tag}");
            let hover = self.hover_value(&key);
            let rm_hover = self.hover_value(&rm_key);
            row = row.child(
                h_flex()
                    .id(key.clone())
                    .h(px(26.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(mix(p.subtle, p.hover, hover * 0.5))
                    .border_1()
                    .border_color(alpha_mul(p.border, hover))
                    .items_center()
                    .child(
                        div()
                            .id(format!("pill:tag:go:{tag}"))
                            .text_size(px(metrics::TEXT_BODY))
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .child(format!("#{tag}"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_nav(NavSel::Tag(tag_jump.clone()), window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(rm_key.clone())
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(crate::palette::RADIUS_PILL))
                            .bg(alpha_mul(p.hover, rm_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, metrics::ICON_INLINE, p.text_tertiary))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&rm_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if batch {
                                    this.batch_toggle_tag(&tag_rm, cx);
                                } else {
                                    this.toggle_tag(&tag_rm, cx);
                                }
                            })),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    })),
            );
        }

        {
            let key = "pill:tag:add";
            let hover = self.hover_value(key);
            row = row.child(
                div()
                    .id(key)
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(if self.interaction.tag_picker_open {
                        p.accent_soft
                    } else {
                        mix(p.subtle, p.hover, hover)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::Plus,
                        metrics::ICON_ROW,
                        if self.interaction.tag_picker_open {
                            p.accent
                        } else {
                            p.text_secondary
                        },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pill:tag:add", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.interaction.tag_picker_open = !this.interaction.tag_picker_open;
                        this.interaction.folder_picker_open = false;
                        cx.notify();
                    })),
            );
        }
        sec = sec.child(row);

        if self.interaction.tag_picker_open {
            let mut picker = v_flex()
                .p(px(metrics::menu::PANEL_PAD))
                .gap(px(metrics::menu::ITEM_GAP))
                .rounded(px(metrics::menu::PANEL_RADIUS))
                // 顺着右侧微灰信息栏同色微沉，与备注 / 来源链接输入框同一色阶；
                // 绝不再贴刺眼纯白亮卡或强投影。
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider);

            let tag_editing =
                matches!(self.interaction.editing.as_ref().map(|e| e.field), Some(EditField::Tag));
            if tag_editing {
                if let Some(ed) = &self.interaction.editing {
                    if let EditInput::Single(st) = &ed.input {
                        picker = picker.child(Input::new(st));
                    }
                }
            } else {
                let new_hover = self.hover_value("pick:tag:new");
                picker = picker.child(
                    div()
                        .id("pick:tag:new")
                        .flex_shrink_0()
                        .h(px(metrics::menu::ROW_H))
                        .px(px(metrics::menu::ROW_PAD_X))
                        .rounded(px(metrics::menu::ROW_RADIUS))
                        .bg(if new_hover > 0.001 {
                            alpha_mul(p.accent_soft, new_hover)
                        } else {
                            transparent()
                        })
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(metrics::menu::FONT))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.accent)
                        .child(crate::i18n::t("＋ 新建标签…"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("pick:tag:new", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.begin_edit(EditField::Tag, window, cx);
                            cx.notify();
                        })),
                );
            }

            let tags = self.collection.tags.clone();
            if !tags.is_empty() {
                picker = picker.child(
                    div()
                        .px(px(2.))
                        .py(px(metrics::menu::SEP_PAD_Y))
                        .child(sep(&p)),
                );
                let mut list = v_flex()
                    .id("pick-scroll")
                    .gap(px(metrics::menu::ITEM_GAP));
                for tc in &tags {
                    let key = format!("pick:tag:{}", tc.name);
                    let hover = self.hover_value(&key);
                    let checked = current.iter().any(|t| t == &tc.name);
                    let name = tc.name.clone();
                    let p2 = self.palette;
                    list = list.child(
                        h_flex()
                            .id(key.clone())
                            .flex_shrink_0()
                            .h(px(metrics::menu::ROW_H))
                            .px(px(metrics::menu::ROW_PAD_X))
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
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(format!("#{}", tc.name)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(metrics::TEXT_BADGE))
                                    .text_color(p2.text_tertiary)
                                    .child(fmt_num(tc.count)),
                            )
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
                                if batch {
                                    this.batch_toggle_tag(&name, cx);
                                } else {
                                    this.toggle_tag(&name, cx);
                                }
                            })),
                    );
                }
                // 短列表不挂滚动：Scrollable 的外壳会把列表撑到 max_h 留白。
                let natural =
                    list_natural_height(tags.len(), metrics::menu::ROW_H, metrics::menu::ITEM_GAP);
                picker = picker.child(if natural > 210.0 {
                    list.max_h(px(210.)).overflow_y_scrollbar().into_any_element()
                } else {
                    list.into_any_element()
                });
            }
            sec = sec.child(picker);
        }
        // 标签组是「归属」块的起点：比组内间距多 4px，形成组间呼吸。
        sec.mt(px(metrics::SPACE_4))
    }

    pub(super) fn render_folders_section(
        &mut self,
        batch: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mut sec =
            v_flex().gap(px(metrics::SPACE_8)).child(section_label(crate::i18n::t("文件夹"), &p));

        let mut current: Vec<String> = Vec::new();
        if batch {
            if let Some(first) = self.collection.sel_items.first() {
                for f in &first.folders {
                    if self.collection.sel_items.iter().all(|i| i.folders.contains(f)) {
                        current.push(f.clone());
                    }
                }
            }
        } else if let Some((_, item, _)) = &self.collection.sel_item {
            current = item.folders.clone();
        }

        let mut row = h_flex().gap(px(6.)).flex_wrap().items_center();
        if current.is_empty() {
            row = row.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("未分类")),
            );
        }
        for fid in &current {
            let name = self
                .collection.folders
                .iter()
                .find(|f| &f.id == fid)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| fid.clone());
            let fid_jump = fid.clone();
            let fid_rm = fid.clone();
            let key = format!("pill:folder:{fid}");
            let rm_key = format!("pill:folder:rm:{fid}");
            let hover = self.hover_value(&key);
            let rm_hover = self.hover_value(&rm_key);
            let tint = crate::folder_tint_for(&self.collection.folders, fid);
            row = row.child(
                h_flex()
                    .id(key.clone())
                    .h(px(26.))
                    .pl(px(9.))
                    .pr(px(6.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(mix(p.subtle, p.hover, hover * 0.5))
                    .border_1()
                    .border_color(alpha_mul(p.border, hover))
                    .items_center()
                    .child(
                        h_flex()
                            .id(format!("pill:folder:go:{fid}"))
                            .gap(px(6.))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, metrics::ICON_ROW, tint))
                            .child(
                                div()
                                    .text_size(px(metrics::TEXT_BODY))
                                    .text_color(p.text_secondary)
                                    .child(name),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_nav(NavSel::Folder(fid_jump.clone()), window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(rm_key.clone())
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(crate::palette::RADIUS_PILL))
                            .bg(alpha_mul(p.hover, rm_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, metrics::ICON_INLINE, p.text_tertiary))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&rm_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if batch {
                                    this.batch_toggle_folder(&fid_rm, cx);
                                } else {
                                    this.toggle_folder(&fid_rm, cx);
                                }
                            })),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    })),
            );
        }

        {
            let key = "pill:folder:add";
            let hover = self.hover_value(key);
            row = row.child(
                div()
                    .id(key)
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(if self.interaction.folder_picker_open {
                        p.accent_soft
                    } else {
                        mix(p.subtle, p.hover, hover)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::Plus,
                        metrics::ICON_ROW,
                        if self.interaction.folder_picker_open {
                            p.accent
                        } else {
                            p.text_secondary
                        },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pill:folder:add", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.interaction.folder_picker_open = !this.interaction.folder_picker_open;
                        this.interaction.tag_picker_open = false;
                        cx.notify();
                    })),
            );
        }
        sec = sec.child(row);

        if self.interaction.folder_picker_open {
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
                                if batch {
                                    this.batch_toggle_folder(&fid, cx);
                                } else {
                                    this.toggle_folder(&fid, cx);
                                }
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
            sec = sec.child(picker);
        }
        sec
    }

    // ---------- 行为 ----------
}
