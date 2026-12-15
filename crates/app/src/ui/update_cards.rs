//! 更新轻浮卡：下载完成后的安装确认轻问询与失败原因轻卡（右下角，不锁死全屏）。

use super::update_badge::update_disc;
use super::widgets::*;
use crate::palette::{alpha_mul, mix, RADIUS_CONTROL, RADIUS_NOTIFICATION};
use crate::update;
use crate::AppView;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

const CARD_RIGHT: f32 = 16.0;
const CARD_BOTTOM: f32 = 16.0;
const ASK_CARD_W: f32 = 336.0;
const FAIL_CARD_W: f32 = 348.0;

impl AppView {
    fn update_card_shell(&self, width: f32) -> Div {
        let p = self.palette;
        v_flex()
            .absolute()
            .right(px(CARD_RIGHT))
            .bottom(px(CARD_BOTTOM))
            .w(px(width))
            .p(px(14.))
            .gap(px(8.))
            .rounded(px(RADIUS_NOTIFICATION))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
    }

    /// 渲染更新浮卡（安装询问 + 失败原因）；两张卡互斥展示。
    pub fn render_update_cards(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(card) = self.render_install_ask_card(cx) {
            out.push(card);
        }
        if let Some(card) = self.render_failure_card(cx) {
            out.push(card);
        }
        out
    }

    fn render_install_ask_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.updates.install_prompt_open {
            return None;
        }
        let defer_available = crate::platform::caps().supports_update_on_quit;
        let model = update::install_ask_card(&self.updates.status, defer_available)?;
        let p = self.palette;
        let primary_key = "update:ask:primary";
        let secondary_key = "update:ask:later";
        let defer_key = "update:ask:defer";
        let primary_hover = self.hover_value(primary_key);
        let secondary_hover = self.hover_value(secondary_key);
        let defer_hover = self.hover_value(defer_key);
        let primary_action = model.primary_action;
        let installer_path = model.installer_path.clone();

        let mut actions = h_flex().justify_end().items_center().gap(px(8.)).child(
            text_button(&p, secondary_key, TextButtonKind::Secondary, secondary_hover)
                .h(px(30.))
                .px(px(11.))
                .cursor_pointer()
                .child(model.secondary_label.clone())
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(secondary_key, if *h { 1.0 } else { 0.0 });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.updates.dismiss_install_prompt();
                    cx.notify();
                })),
        );
        actions = actions.child(
            text_button(&p, primary_key, TextButtonKind::Primary, primary_hover)
                .h(px(30.))
                .px(px(12.))
                .cursor_pointer()
                .child(model.primary_label.clone())
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(primary_key, if *h { 1.0 } else { 0.0 });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    match primary_action {
                        update::AskPrimaryAction::InstallAndRestart => {
                            this.restart_update_now(cx);
                        }
                        update::AskPrimaryAction::OpenInstaller => {
                            let opened = installer_path
                                .as_deref()
                                .map(update::open_installer)
                                .unwrap_or(false);
                            if opened {
                                this.updates.dismiss_install_prompt();
                            } else {
                                this.show_notice(
                                    crate::i18n::t("无法打开更新包，请打开安装包位置手动完成更新")
                                        .to_string(),
                                );
                            }
                        }
                    }
                    cx.notify();
                })),
        );

        let mut card = self.update_card_shell(ASK_CARD_W).child(
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(update_disc(&p, &update::BadgeVisual::Staged, 0.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.4))
                        .text_color(p.text)
                        .child(model.title.clone()),
                ),
        );
        card = card.child(
            div()
                .text_size(px(12.))
                .line_height(relative(1.5))
                .text_color(p.text_secondary)
                .child(model.body.clone()),
        );
        card = card.child(actions);
        if model.show_defer {
            card = card.child(
                v_flex()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(p.divider)
                    .child(
                        h_flex().justify_end().child(
                            text_button(&p, defer_key, TextButtonKind::Ghost, defer_hover)
                                .h(px(22.))
                                .px(px(4.))
                                .text_size(px(11.5))
                                .text_color(mix(p.text_tertiary, p.text, defer_hover))
                                .cursor_pointer()
                                .child(crate::i18n::t("下次退出时更新").to_string())
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(defer_key, if *h { 1.0 } else { 0.0 });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.defer_update_to_quit(cx);
                                })),
                        ),
                    ),
            );
        }
        Some(card.into_any_element())
    }

    fn render_failure_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.updates.failure_card_open {
            return None;
        }
        let installer_exists = update::installer_file_exists(&self.updates.status);
        let view = update::failure_view(&self.updates.status, installer_exists)?;
        let p = self.palette;
        let close_key = "update:fail:close";
        let retry_key = "update:fail:retry";
        let open_key = "update:fail:open";
        let website_key = "update:fail:website";
        let detail_key = "update:fail:detail";
        let copy_key = "update:fail:copy";
        let close_hover = self.hover_value(close_key);
        let retry_hover = self.hover_value(retry_key);
        let open_hover = self.hover_value(open_key);
        let website_hover = self.hover_value(website_key);
        let detail_hover = self.hover_value(detail_key);
        let copy_hover = self.hover_value(copy_key);
        let detail_open = self.updates.failure_detail_open;
        let raw = view.raw.clone();
        let installer_path = view.installer_path.clone();

        let close_btn = div()
            .id(close_key)
            .w(px(24.))
            .h(px(24.))
            .rounded(px(RADIUS_CONTROL))
            .bg(alpha_mul(p.hover, close_hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(
                IconName::X,
                12.,
                mix(p.text_tertiary, p.text, close_hover),
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target(close_key, if *h { 1.0 } else { 0.0 });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.updates.close_failure_card();
                cx.notify();
            }));

        let detail_links = h_flex().items_center().gap(px(10.)).child(
            text_button(&p, detail_key, TextButtonKind::Ghost, detail_hover)
                .h(px(22.))
                .px(px(4.))
                .text_size(px(11.5))
                .text_color(mix(p.text_tertiary, p.text, detail_hover))
                .cursor_pointer()
                .child(if detail_open {
                    crate::i18n::t("收起详情").to_string()
                } else {
                    crate::i18n::t("查看详情").to_string()
                })
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(detail_key, if *h { 1.0 } else { 0.0 });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.updates.toggle_failure_detail();
                    cx.notify();
                })),
        );
        let raw_for_copy = raw.clone();
        let detail_links = detail_links.child(
            text_button(&p, copy_key, TextButtonKind::Ghost, copy_hover)
                .h(px(22.))
                .px(px(4.))
                .text_size(px(11.5))
                .text_color(mix(p.text_tertiary, p.text, copy_hover))
                .cursor_pointer()
                .child(crate::i18n::t("复制错误详情").to_string())
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(copy_key, if *h { 1.0 } else { 0.0 });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(raw_for_copy.clone()));
                    this.show_notice(crate::i18n::t("已复制错误详情").to_string());
                    cx.notify();
                })),
        );

        let mut actions = h_flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(8.))
            .child(
                text_button(&p, retry_key, TextButtonKind::Primary, retry_hover)
                    .h(px(30.))
                    .px(px(12.))
                    .cursor_pointer()
                    .child(view.retry_label.clone())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target(retry_key, if *h { 1.0 } else { 0.0 });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.retry_update_failure(cx);
                        cx.notify();
                    })),
            );
        if view.can_open_installer {
            let open_path = installer_path.clone();
            actions = actions.child(
                text_button(&p, open_key, TextButtonKind::Secondary, open_hover)
                    .h(px(30.))
                    .px(px(11.))
                    .cursor_pointer()
                    .child(crate::i18n::t("打开安装包").to_string())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target(open_key, if *h { 1.0 } else { 0.0 });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(path) = open_path.as_deref() {
                            if !update::open_installer(path) {
                                this.show_notice(
                                    crate::i18n::t("无法打开更新包，请打开安装包位置手动完成更新")
                                        .to_string(),
                                );
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        actions = actions.child(
            text_button(&p, website_key, TextButtonKind::Ghost, website_hover)
                .h(px(30.))
                .px(px(8.))
                .cursor_pointer()
                .text_color(mix(p.text_secondary, p.text, website_hover))
                .child(crate::i18n::t("前往官网下载").to_string())
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(website_key, if *h { 1.0 } else { 0.0 });
                    cx.notify();
                }))
                .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                    update::open_website();
                    cx.notify();
                })),
        );

        let mut card = self.update_card_shell(FAIL_CARD_W).child(
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(update_disc(&p, &update::BadgeVisual::Failed, 0.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(view.title.clone()),
                )
                .child(close_btn),
        );
        card = card.child(
            div()
                .text_size(px(12.))
                .line_height(relative(1.5))
                .text_color(p.text_secondary)
                .child(view.reason.clone()),
        );
        card = card.child(detail_links);
        if detail_open {
            card = card.child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(p.subtle)
                    .text_size(px(11.))
                    .line_height(relative(1.45))
                    .text_color(p.text_tertiary)
                    .child(raw),
            );
        }
        card = card.child(actions);
        Some(card.into_any_element())
    }
}
