//! 统一导出弹窗的「自选文件夹」目标（Markdown ＋ 配图文件夹）。
//!
//! 复用 `Job::ObsidianExport`（`plain_folder: true`），跳过 Obsidian CLI 与 `.obsidian/`，
//! 把正文与配图直写到用户选中的任意本机目录，并在勾选后调用系统壳层打开该目录。

use super::fields::{
    form_row, trigger_chevron, trigger_main, trigger_shell, TRIGGER_H, TRIGGER_PAD_X,
};
use super::theme::ExportStyle;
use super::*;

impl AppView {
    pub(super) fn render_folder_target_card(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let (folder_dir, exporting, error) = {
            let q = self.quiet_integration.quiet_dialog.as_ref()?;
            (q.folder_dir.clone(), q.exporting, q.obsidian.error.clone())
        };
        let s = ExportStyle::for_palette(self.palette.is_dark);
        let p = self.palette;
        let dir_hover = self.hover_value("qd:folder-dir");
        let (label, muted) = match folder_dir.as_ref() {
            Some(path) => (path.display().to_string(), false),
            None => (crate::i18n::t("选择导出文件夹…").to_string(), true),
        };

        let mut card = v_flex().w_full().flex_shrink_0();
        if let Some(err) = error {
            card = card.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(9.))
                    .bg(alpha_mul(p.danger, 0.10))
                    .border_1()
                    .border_color(alpha_mul(p.danger, 0.28))
                    .child(icon_el(IconName::CircleAlert, 14., p.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.danger)
                            .child(err),
                    ),
            );
        }
        card = card
            .child(form_row(
                &s,
                crate::i18n::t("导出格式"),
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(TRIGGER_H))
                    .px(px(TRIGGER_PAD_X))
                    .items_center()
                    .text_size(px(12.))
                    .text_color(s.text)
                    .child(crate::i18n::t("Markdown ＋ 配图文件夹")),
            ))
            .child(form_row(
                &s,
                crate::i18n::t("存放目录"),
                trigger_shell(&s, "qd:folder-dir", false, !exporting, dir_hover)
                    .child(trigger_main(
                        &s,
                        icon_el(IconName::Folder, 15., s.text3),
                        label,
                        muted,
                    ))
                    .child(trigger_chevron(&s, false))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:folder-dir", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .when(!exporting, |d| {
                        d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.pick_export_folder(cx);
                        }))
                    }),
            ));
        Some(card)
    }

    pub(crate) fn pick_export_folder(&mut self, cx: &mut Context<Self>) {
        let title = crate::i18n::t("选择导出文件夹");
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(title).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                    if !q.exporting {
                        q.folder_dir = Some(path.clone());
                        q.obsidian.error = None;
                        this.quiet_integration.last_export_folder = Some(path);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn submit_folder_export(&mut self, cx: &mut Context<Self>) {
        self.flush_highlight_note(cx);
        let kinds = self.quiet_selection_kinds();
        let all_images = selection_all_images(&kinds);
        let title_val = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|qd| qd.title_input.read(cx).value().to_string())
            .unwrap_or_default();
        let bilingual = self.settings.translation.export_bilingual.then(|| self.settings.translation.target_lang_code());
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|qd| {
            if qd.exporting {
                return None;
            }
            let Some(dest_dir) = qd.folder_dir.clone() else {
                qd.obsidian.error = Some(crate::i18n::t("请先选择导出文件夹").to_string());
                return None;
            };
            let title_override = if qd.ids.len() == 1 {
                let trimmed = title_val.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            } else {
                None
            };
            qd.exporting = true;
            qd.error = None;
            qd.obsidian.error = None;
            qd.export_done = 0;
            qd.export_total = qd.ids.len();
            qd.export_current.clear();
            Some(Job::ObsidianExport {
                ids: qd.ids.clone(),
                vault_root: dest_dir,
                note_folder: String::new(),
                include_highlights: qd.include_highlights && !all_images,
                open_after: qd.open_after,
                title_override,
                plain_folder: true,
                target_lang: bilingual.clone(),
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
        }
        cx.notify();
    }
}
