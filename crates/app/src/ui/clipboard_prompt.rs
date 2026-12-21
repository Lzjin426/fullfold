//! 右上角剪贴板图片轻浮条：缩略图 + 尺寸信息 + 加入收件箱 / 忽略，不阻塞主窗口浏览。

use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{RADIUS_CONTROL, RADIUS_NOTIFICATION};
use crate::state::clipboard_prompt::ClipboardPromptPhase;
use crate::ui::metrics;
use crate::ui::widgets::{TextButtonKind, media_inner_radius, popup_shadow, text_button};
use crate::{AppView, Instant};

/// 浮条宽度；窄窗时向视口两侧留白收缩。
pub(crate) const CLIPBOARD_PROMPT_W: f32 = 420.0;
const THUMB_SIZE: f32 = 56.0;
const BUTTON_H: f32 = 28.0;
const PROMPT_RIGHT: f32 = 16.0;
const PROMPT_TOP_SHIFT: f32 = 6.0;
const PROMPT_BASE_H: f32 = 86.0;
const PROMPT_FAILED_H: f32 = 116.0;

/// 剪贴板浮条的保守排除矩形（绝对逻辑坐标）：含入场位移与失败态错误行余量，
/// 供原生 WebView 裁剪/遮挡判定共用，避免浮条左半被原生层盖住。
pub(crate) fn clipboard_prompt_exclude_rect(
    viewport_w: f32,
    failed: bool,
) -> crate::platform::webview::LogicalRect {
    let width = CLIPBOARD_PROMPT_W.min((viewport_w - 24.0).max(280.0));
    let height = if failed { PROMPT_FAILED_H } else { PROMPT_BASE_H };
    crate::platform::webview::LogicalRect::new(
        (viewport_w - PROMPT_RIGHT - width).max(0.0),
        crate::ui::notifications::NOTICE_TOP - PROMPT_TOP_SHIFT,
        width,
        height,
    )
}

impl AppView {
    pub(crate) fn render_clipboard_prompt(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.clipboard_prompt.prompt.as_ref()?;
        let now = Instant::now();
        let alpha = prompt.alpha(now);
        if alpha <= 0.001 {
            return None;
        }
        let p = self.palette;
        let width = CLIPBOARD_PROMPT_W.min((self.viewport_w - 24.0).max(280.0));
        let importing = matches!(prompt.phase, ClipboardPromptPhase::Importing);
        let failed = matches!(prompt.phase, ClipboardPromptPhase::Failed(_));
        let error_text = match &prompt.phase {
            ClipboardPromptPhase::Failed(reason) => Some(crate::i18n::tf(
                "导入失败：{reason}",
                &[("reason", reason.clone())],
            )),
            _ => None,
        };
        let title = crate::i18n::t("剪贴板里有张图片");
        let meta = format!(
            "{} × {} · {}",
            prompt.width,
            prompt.height,
            crate::video_intake::bytes_label(prompt.byte_len)
        );

        let inner_radius = media_inner_radius(RADIUS_CONTROL, 1.0);
        let thumb = div()
            .w(px(THUMB_SIZE))
            .h(px(THUMB_SIZE))
            .flex_shrink_0()
            .rounded(px(RADIUS_CONTROL))
            .bg(p.subtle)
            .border_1()
            .border_color(p.border)
            .overflow_hidden()
            .child(
                img(Arc::clone(&prompt.preview))
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(px(inner_radius)),
            );

        let mut info = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(metrics::SPACE_2))
            .child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(title),
            )
            .child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_secondary)
                    .child(meta),
            );
        if let Some(error_text) = error_text {
            info = info.child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .line_height(relative(metrics::LH_CAPTION))
                    .text_color(p.danger)
                    .child(error_text),
            );
        }

        let ignore_key = "clip-prompt:ignore";
        let ignore_hover = if importing {
            0.0
        } else {
            self.hover_value(ignore_key)
        };
        let ignore_btn = text_button(&p, ignore_key, TextButtonKind::Secondary, ignore_hover)
            .h(px(BUTTON_H))
            .px(px(metrics::SPACE_8))
            .when(importing, |d| d.opacity(0.45))
            .child(crate::i18n::t("忽略"))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if importing {
                    return;
                }
                this.set_hover_target(ignore_key, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.ignore_clipboard_prompt(cx);
            }));

        let add_key = "clip-prompt:add";
        let add_hover = if importing {
            0.0
        } else {
            self.hover_value(add_key)
        };
        let add_label = if importing {
            crate::i18n::t("正在加入…")
        } else if failed {
            crate::i18n::t("重试")
        } else {
            crate::i18n::t("加入收件箱")
        };
        let add_btn = text_button(&p, add_key, TextButtonKind::Primary, add_hover)
            .h(px(BUTTON_H))
            .px(px(metrics::SPACE_12))
            .when(importing, |d| d.opacity(0.6))
            .child(add_label)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if importing {
                    return;
                }
                this.set_hover_target(add_key, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.start_clipboard_prompt_import(cx);
            }));

        let card = h_flex()
            .id("clip-prompt:card")
            .absolute()
            .top(px(crate::ui::notifications::NOTICE_TOP))
            .right(px(PROMPT_RIGHT))
            .w(px(width))
            .p(px(metrics::SPACE_12))
            .gap(px(metrics::SPACE_12))
            .items_center()
            .rounded(px(RADIUS_NOTIFICATION))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .opacity(alpha)
            .mt(px(-PROMPT_TOP_SHIFT * (1.0 - alpha)))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.clipboard_prompt_hover(*hovered, Instant::now());
                cx.notify();
            }))
            .child(thumb)
            .child(info)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(metrics::SPACE_6))
                    .child(ignore_btn)
                    .child(add_btn),
            );
        Some(card.into_any_element())
    }
}
