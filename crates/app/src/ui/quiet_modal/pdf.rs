//! 统一导出弹窗的「PDF」目标：A4 清爽单栏，直存系统「下载」文件夹。

use super::fields::{form_row, trigger_main, trigger_shell, TRIGGER_H, TRIGGER_PAD_X};
use super::theme::ExportStyle;
use super::*;

impl AppView {
    pub(super) fn render_pdf_target_card(&mut self, _cx: &mut Context<Self>) -> Option<Div> {
        let s = ExportStyle::for_palette(self.palette.is_dark);
        let p = self.palette;
        let mut card = v_flex().w_full().flex_shrink_0();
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
                    .child(crate::i18n::t("A4 PDF · 清爽单栏")),
            ))
            .child(form_row(
                &s,
                crate::i18n::t("存放位置"),
                trigger_shell(&s, "qd:pdf-dir", false, false, 0.)
                    .child(trigger_main(
                        &s,
                        icon_el(IconName::Download, 15., s.pdf),
                        crate::i18n::t("系统「下载」文件夹").to_string(),
                        false,
                    )),
            ));
        let _ = p;
        Some(card)
    }
}
