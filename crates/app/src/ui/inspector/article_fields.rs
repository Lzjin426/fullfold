//! 文章 / 视频信息栏的专属字段：样例化的纯文本标签、单行文件夹下拉与底部「导出…」。

use crate::api::Item;

use super::*;

impl AppView {
    /// 当前信息栏是否展示文章 / 视频：只有这两类走样例的纯文本标签与单行文件夹下拉。
    pub(super) fn article_like_inspector(&self) -> bool {
        matches!(
            self.collection.sel_item.as_ref().map(|(_, item, _)| item.kind),
            Some(ItemKind::Article | ItemKind::Video)
        )
    }

    pub(super) fn render_article_tags_section(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current = self
            .collection
            .sel_item
            .as_ref()
            .map(|(_, item, _)| item.tags.clone())
            .unwrap_or_default();
        let mut row = h_flex().gap(px(5.)).flex_wrap().items_center();
        if current.is_empty() {
            row = row.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("无标签")),
            );
        }
        for tag in &current {
            let key = format!("art:tag:{tag}");
            let hover = self.hover_value(&key);
            let tag_jump = tag.clone();
            row = row.child(
                div()
                    .id(key.clone())
                    .h(px(25.))
                    .max_w(px(240.))
                    .px(px(7.))
                    .rounded(px(8.))
                    .bg(mix(p.raised, p.hover, hover * 0.5))
                    .border_1()
                    .border_color(alpha_mul(p.border, 0.9))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(format!("# {tag}"))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_nav(NavSel::Tag(tag_jump.clone()), window, cx);
                    })),
            );
        }
        let edit_key = "art:tag:edit";
        let edit_hover = self.hover_value(edit_key);
        row = row.child(
            div()
                .id(edit_key).relative().child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "art:tag:edit".into()))
                .w(px(25.))
                .h(px(25.))
                .flex_shrink_0()
                .rounded(px(12.5))
                .bg(mix(p.raised, p.hover, edit_hover))
                .border_1()
                .border_color(alpha_mul(p.border, 0.9))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(IconName::Plus, 12., p.text_secondary))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(edit_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                    let pos = ev.position();
                    this.open_tag_popover(false, false, Some("art:tag:edit"), (pos.x.into(), pos.y.into()), window, cx);
                })),
        );
        v_flex()
            .mt(px(metrics::SPACE_4))
            .gap(px(metrics::SPACE_8))
            .child(section_label(crate::i18n::t("标签"), &p))
            .child(row)
    }

    pub(super) fn render_article_folder_section(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current: Vec<String> = self
            .collection
            .sel_item
            .as_ref()
            .map(|(_, item, _)| item.folders.clone())
            .unwrap_or_default();
        let label = if current.is_empty() {
            crate::i18n::t("未分类").to_string()
        } else {
            current
                .iter()
                .map(|fid| {
                    self.collection
                        .folders
                        .iter()
                        .find(|f| &f.id == fid)
                        .map(|f| f.name.clone())
                        .unwrap_or_else(|| fid.clone())
                })
                .collect::<Vec<_>>()
                .join("、")
        };
        let tint = current
            .first()
            .map(|fid| crate::folder_tint_for(&self.collection.folders, fid))
            .unwrap_or(p.text_tertiary);
        let key = "art:folder-choice";
        let hover = self.hover_value(key);
        let open = self.interaction.folder_picker_open;
        let mut sec = v_flex()
            .gap(px(metrics::SPACE_8))
            .child(section_label(crate::i18n::t("文件夹"), &p))
            .child(
                h_flex()
                    .id(key)
                    .h(px(25.))
                    .px(px(5.))
                    .gap(px(5.))
                    .rounded(px(8.))
                    .bg(if hover > 0.001 || open {
                        alpha_mul(p.hover, hover.max(0.6))
                    } else {
                        transparent()
                    })
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(crate::palette::mix(p.text_secondary, p.text, hover))
                    .child(icon_el(IconName::Folder, 13., tint))
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_ellipsis()
                            .child(label),
                    )
                    .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.interaction.folder_picker_open = !this.interaction.folder_picker_open;
                        this.interaction.tag_picker_open = false;
                        cx.notify();
                    })),
            );
        if let Some(picker) = self.render_folder_tree_picker(false, true, &current, cx) {
            sec = sec.child(picker);
        }
        sec
    }

    pub(super) fn render_article_export_button(
        &mut self,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let id = item.id.clone();
        let key = "insp:art:export";
        let hover = self.hover_value(key);
        let button = h_flex()
            .id(key)
            .w_full()
            .h(px(30.))
            .gap(px(5.))
            .rounded(px(9.))
            .bg(mix(p.raised, p.hover, hover))
            .border_1()
            .border_color(p.border)
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .child(icon_el(IconName::Share2, 14., p.text_tertiary))
            .child(crate::i18n::t("导出…"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let target = this
                    .settings
                    .export_target
                    .as_deref()
                    .and_then(crate::ui::quiet_modal::ExportTarget::from_str)
                    .unwrap_or(crate::ui::quiet_modal::ExportTarget::Quiet);
                this.open_export_dialog(vec![id.clone()], target, window, cx);
            }));
        div().w_full().mt(px(15.)).mb(px(2.)).child(button)
    }
}
