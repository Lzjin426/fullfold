//! 回收站专属信息栏：沿用现有控件与间距，提供预览、标题、原位提示、恢复 / 彻底删除与元信息。

use super::*;
use crate::state::external_search::selection_has_external_ids;

impl AppView {
    pub(super) fn render_trash_inspector_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let ids = self.collection.selection.clone();
        let multi = ids.len() > 1;

        let mut panel = v_flex().w_full().gap(px(metrics::SPACE_8)).child(if multi {
            self.render_multi_header(window, cx).into_any_element()
        } else {
            self.render_trash_single_preview(cx)
        });

        if multi {
            panel = panel.child(
                h_flex()
                    .pt(px(6.))
                    .gap(px(7.))
                    .child(self.trash_restore_btn(ids.clone(), cx))
                    .child(self.trash_purge_btn(ids, cx)),
            );
            return panel;
        }

        let (label, meta) = if let Some((_, item, _)) = self.collection.sel_item.clone() {
            let folder_names: Vec<String> = item
                .folders
                .iter()
                .map(|fid| {
                    self.collection
                        .folders
                        .iter()
                        .find(|f| &f.id == fid)
                        .map(|f| f.name.clone())
                        .unwrap_or_else(|| fid.clone())
                })
                .collect();
            let folder_label = if folder_names.is_empty() {
                crate::i18n::t("未分类").to_string()
            } else {
                folder_names.join("、")
            };
            let meta = self.detail_row(
                crate::i18n::t("尺寸"),
                format!("{} × {}", item.width, item.height),
            );
            let meta = v_flex()
                .pt(px(10.))
                .mt(px(2.))
                .border_t_1()
                .border_color(p.divider)
                .gap(px(metrics::SPACE_8))
                .child(meta)
                .child(self.detail_row(crate::i18n::t("文件夹"), folder_label));
            (Some(item.title.clone()), Some(meta))
        } else {
            (None, None)
        };

        if let Some(label) = label {
            panel = panel.child(
                div()
                    .mt(px(4.))
                    .text_size(px(14.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(1.45))
                    .text_color(p.text)
                    .child(label),
            );
        }
        panel = panel
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("恢复后将回到原位置")),
            )
            .child(
                h_flex()
                    .pt(px(6.))
                    .gap(px(7.))
                    .child(self.trash_restore_btn(ids.clone(), cx))
                    .child(self.trash_purge_btn(ids, cx)),
            );
        if let Some(meta) = meta {
            panel = panel.child(meta);
        }
        panel
    }

    fn trash_restore_btn(&self, ids: Vec<ItemId>, cx: &mut Context<Self>) -> Stateful<Div> {
        self.insp_action_btn(
            "trash-insp:restore",
            IconName::RotateCcw,
            crate::i18n::t("恢复"),
            false,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("trash-insp:restore", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if !ids.is_empty() && !selection_has_external_ids(&ids) {
                this.bg.send(Job::Restore(ids.clone()));
                this.show_notice(crate::i18n::t("已恢复选中素材").into());
                cx.notify();
            }
        }))
    }

    fn trash_purge_btn(&self, ids: Vec<ItemId>, cx: &mut Context<Self>) -> Stateful<Div> {
        self.insp_action_btn(
            "trash-insp:purge",
            IconName::Trash,
            crate::i18n::t("彻底删除"),
            true,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("trash-insp:purge", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if !ids.is_empty() && !selection_has_external_ids(&ids) {
                this.open_confirm_purge_dialog(ids.clone(), cx);
            }
        }))
    }

    fn render_trash_single_preview(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some((_, item, _)) = self.collection.sel_item.clone() else {
            return v_flex()
                .pt(px(32.))
                .w_full()
                .items_center()
                .text_size(px(metrics::TEXT_BODY))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("加载中…"))
                .into_any_element();
        };
        if !show_inspector_preview(self.modal.overlay.as_ref().map(|ov| ov.mode)) {
            return div().into_any_element();
        }
        let thumb = self.thumb_for(&item.id, 1024);
        let radius = crate::ui::widgets::media_inner_radius(crate::palette::RADIUS_CARD, 1.0);
        let c0 = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let c1 = item.palette.get(2).map(|c| hex_to_hsla(c)).unwrap_or(c0);
        let preview_id = item.id.clone();
        div()
            .id("insp:preview")
            .relative()
            .w_full()
            .h(px(184.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(mix(c0, c1, 0.35))
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden()
            .children(thumb.map(|path| {
                crate::ui::widgets::asset_img(path.as_path())
                    .size_full()
                    .rounded(px(radius))
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.library.image_cache)
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(ix) = this
                    .collection
                    .items
                    .iter()
                    .position(|i| i.id == preview_id)
                {
                    if this.space == crate::AppSpace::Gallery {
                        this.open_quicklook_from_gallery(ix, window, cx);
                    } else {
                        this.open_any(ix, window, cx);
                    }
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}
