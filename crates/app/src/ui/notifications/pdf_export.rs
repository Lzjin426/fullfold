//! 右下角 A4 PDF 导出轻提示（成功可打开/定位，失败可重试）。

use crate::AppView;
use crate::palette::{RADIUS_TOAST, alpha_mul, mix};
use crate::state::pdf_export::{PdfExportToast, PdfToastTone};
use crate::ui::widgets::{TextButtonKind, icon_el, popup_shadow, text_button};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

impl AppView {
    pub(crate) fn render_pdf_export_toast(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let now = Instant::now();
        self.pdf_export.tick(now);
        let toast = self.pdf_export.toast.clone()?;
        let alpha = if cx.reduce_motion() || !crate::motion::ui_motion_enabled() {
            1.0
        } else {
            toast.alpha(now)
        };
        if alpha <= 0.001 {
            return None;
        }
        let ok_tint = if p.is_dark {
            crate::palette::with_alpha(0x4ADE80, 1.0)
        } else {
            crate::palette::with_alpha(0x16A34A, 1.0)
        };
        let (icon, tint, tile_bg) = match toast.tone {
            PdfToastTone::Success => (
                IconName::CircleCheck,
                ok_tint,
                alpha_mul(ok_tint, 0.12),
            ),
            PdfToastTone::Failure => (
                IconName::CircleAlert,
                p.danger,
                alpha_mul(p.danger, 0.12),
            ),
        };
        let max_w = (self.viewport_w - 32.0).clamp(280.0, 520.0);
        let mut card = h_flex()
            .id("pdf-toast:root")
            .absolute()
            .right(px(16.))
            .bottom(px(16.))
            .max_w(px(max_w))
            .min_h(px(52.))
            .px(px(12.))
            .py(px(10.))
            .gap(px(10.))
            .rounded(px(RADIUS_TOAST))
            .bg(p.raised)
            .border_1()
            .border_color(mix(p.border, tint, 0.18))
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .items_center()
            .opacity(alpha)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                let now = Instant::now();
                if let Some(toast) = &mut this.pdf_export.toast {
                    toast.hover(*hovered, now);
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(tile_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_el(icon, 14., tint)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(title_for(&toast)),
                    )
                    .when_some(
                        toast.path.as_ref().and_then(|path| path.file_name()).map(|n| n.to_string_lossy().into_owned()),
                        |d, name| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(name),
                            )
                        },
                    ),
            );
        match toast.tone {
            PdfToastTone::Success => {
                let open_h = self.hover_value("pdf-toast:open");
                let mut open_btn = text_button(&p, "pdf-toast:open", TextButtonKind::AccentSoft, open_h)
                    .h(px(26.))
                    .px(px(9.))
                    .flex_shrink_0()
                    .child(crate::i18n::t("打开文件"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pdf-toast:open", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.open_pdf_toast_file(cx);
                    }));
                #[cfg(feature = "devtools")]
                {
                    open_btn = open_btn.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.pdf_toast_open.clone(),
                    ));
                }
                card = card.child(open_btn);
                let reveal_h = self.hover_value("pdf-toast:reveal");
                let mut reveal_btn = text_button(&p, "pdf-toast:reveal", TextButtonKind::Ghost, reveal_h)
                    .h(px(26.))
                    .px(px(8.))
                    .flex_shrink_0()
                    .child(crate::i18n::t(crate::platform::caps().reveal_in_file_manager_label))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pdf-toast:reveal", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.reveal_pdf_toast_file(cx);
                    }));
                #[cfg(feature = "devtools")]
                {
                    reveal_btn = reveal_btn.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.pdf_toast_reveal.clone(),
                    ));
                }
                card = card.child(reveal_btn);
                card = card.child(close_button(self, toast.id, cx));
            }
            PdfToastTone::Failure => {
                let retry_h = self.hover_value("pdf-toast:retry");
                let mut retry_btn = text_button(&p, "pdf-toast:retry", TextButtonKind::AccentSoft, retry_h)
                    .h(px(26.))
                    .px(px(9.))
                    .flex_shrink_0()
                    .child(crate::i18n::t("重试"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pdf-toast:retry", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.retry_pdf_export(cx);
                    }));
                #[cfg(feature = "devtools")]
                {
                    retry_btn = retry_btn.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.pdf_toast_retry.clone(),
                    ));
                }
                card = card.child(retry_btn);
                card = card.child(close_button(self, toast.id, cx));
            }
        }
        #[cfg(feature = "devtools")]
        {
            card = card.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.pdf_toast_root.clone(),
            ));
        }
        Some(card.into_any_element())
    }
}

fn title_for(toast: &PdfExportToast) -> String {
    match toast.tone {
        PdfToastTone::Success => toast.text.clone(),
        PdfToastTone::Failure => toast.text.clone(),
    }
}

fn close_button(app: &mut AppView, toast_id: u64, cx: &mut Context<AppView>) -> AnyElement {
    let p = app.palette;
    let hover = app.hover_value("pdf-toast:close");
    let mut button = div()
        .id("pdf-toast:close")
        .flex_shrink_0()
        .w(px(24.))
        .h(px(24.))
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(alpha_mul(p.hover, hover))
        .child(icon_el(IconName::X, 12., p.text_tertiary))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("pdf-toast:close", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if this
                .pdf_export
                .toast
                .as_ref()
                .is_some_and(|toast| toast.id == toast_id)
            {
                this.pdf_export.dismiss();
            }
            cx.notify();
        }));
    #[cfg(feature = "devtools")]
    {
        button = button.child(crate::devtools::rect_probe(
            app.devtools_hub.rects.pdf_toast_close.clone(),
        ));
    }
    let _ = app;
    button.into_any_element()
}
