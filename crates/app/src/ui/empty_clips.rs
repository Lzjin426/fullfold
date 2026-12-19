//! 剪藏空库引导（对齐 v9 主稿场景 58）：book-open 线稿 + 「还没有剪藏」+ 一句说明 + 主按钮。
//!
//! 未连接插件时展示「连接浏览器插件，保存第一篇网页。」与深色主按钮「连接浏览器插件」；
//! 已连接时换成引导打开网页的文案，按钮统一走现有真实扩展引导 / 配对流程。

use crate::palette::Palette;
use crate::ui::widgets::{icon_el, text_button, TextButtonKind};
use crate::{AppView, AppSpace};
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::*;

/// 剪藏空库（主区/空态）内容块。
pub(crate) fn empty_clips_cta(
    p: &Palette,
    connected: bool,
    hover: f32,
    cx: &mut Context<AppView>,
) -> Div {
    let label = if connected {
        crate::i18n::t("试试剪藏网页")
    } else {
        crate::i18n::t("连接浏览器插件")
    };
    let desc = if connected {
        crate::i18n::t("打开一篇网页，点浏览器里的 Fullfold 保存到这里。")
    } else {
        crate::i18n::t("连接浏览器插件，保存第一篇网页。")
    };
    let cta = text_button(p, "empty:primary", TextButtonKind::Primary, hover)
        .h(px(32.))
        .px(px(14.))
        .cursor_pointer()
        .child(label)
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("empty:primary", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.open_extension_guide(true);
            cx.notify();
        }));
    v_flex()
        .items_center()
        .gap(px(10.))
        .child(icon_el(IconName::BookOpen, 34., p.text_tertiary))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .child(crate::i18n::t("还没有剪藏")),
        )
        .child(
            div()
                .text_size(px(12.5))
                .line_height(relative(1.45))
                .text_color(p.text_tertiary)
                .child(desc),
        )
        .child(div().h(px(4.)))
        .child(cta)
}

/// 保持剪藏空间与空库判定单一入口：当前空间为剪藏且总量为零。
pub(crate) fn clips_library_empty(space: AppSpace, all: usize, archived: usize, trashed: usize) -> bool {
    space == AppSpace::Clips && all == 0 && archived == 0 && trashed == 0
}
