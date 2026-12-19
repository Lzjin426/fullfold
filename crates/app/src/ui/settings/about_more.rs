//! 设置 → 关于：更多链接（官网 / 仓库 / MIT 许可）与版本历史。

use super::rows::*;
use super::*;
use crate::palette::alpha_mul;

impl AppView {
    pub(super) fn render_about_more(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let pkg_version = env!("CARGO_PKG_VERSION");
        let ok = ok_text(s);
        // ---- 2. 更多：官网 / 开源仓库 / MIT 许可 ----
        let site_hover = self.hover_value("set:about:site");
        let repo_hover = self.hover_value("set:about:repo");
        let license_hover = self.hover_value("set:about:license");
        let site_link = update::ABOUT_LINKS[0];
        let repo_link = update::ABOUT_LINKS[1];
        let link_fg = |h: f32| crate::palette::mix(s.text2, s.text_strong, h);
        let site_row = setting_row_custom(
            s,
            row_info(s, "Fullfold", Some(crate::i18n::t("官网与使用帮助").to_string())),
            button_shell(s, "set:about:site", SettingsButtonKind::Ghost, site_hover, true)
                .text_size(px(12.))
                .child(site_link.host)
                .child(icon_el(IconName::ExternalLink, 11.5, link_fg(site_hover)))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:about:site", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                    update::open_website();
                    cx.notify();
                })),
        );
        let repo_row = setting_row_custom(
            s,
            row_info(
                s,
                crate::i18n::t(repo_link.title),
                Some(repo_link.host.to_string()),
            ),
            button_shell(s, "set:about:repo", SettingsButtonKind::Ghost, repo_hover, true)
                .text_size(px(12.))
                .child(crate::i18n::t("打开"))
                .child(icon_el(IconName::ExternalLink, 11.5, link_fg(repo_hover)))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:about:repo", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                    update::open_project();
                    cx.notify();
                })),
        );
        let license_row = setting_row_custom(
            s,
            row_info(
                s,
                crate::i18n::t("开源许可"),
                Some(crate::i18n::t("MIT License · 可自由使用、修改与分发").to_string()),
            ),
            button_shell(s, "set:about:license", SettingsButtonKind::Ghost, license_hover, true)
                .text_size(px(12.))
                .child("MIT")
                .child(icon_el(IconName::ChevronRight, 12., s.text3))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:about:license", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.bg.send(crate::bg::Job::OpenUrl(update::LICENSE_URL.to_string()));
                    cx.notify();
                })),
        );
        let links_section = section(
            crate::i18n::t("更多"),
            s,
            vec![site_row, repo_row, license_row],
        );

        // ---- 3. 版本历史：沿用无边框微灰面块里的可折叠版本行 ----
        let mut history_items: Vec<Div> = Vec::new();
        for release in crate::whats_new::RELEASES.iter() {
            let expanded = self.updates.version_history_open == Some(release.version);
            let is_current = release.version == pkg_version;
            let header = h_flex()
                .id(format!("set:ver:toggle:{}", release.version))
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .min_h(px(ROW_MIN_H))
                .cursor_pointer()
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text)
                                .child(format!("v{}", release.version)),
                        )
                        .when(is_current, |d| {
                            d.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(crate::palette::RADIUS_PILL))
                                    .bg(alpha_mul(ok, 0.12))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ok)
                                    .child(crate::i18n::t("当前版本")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.5))
                        .text_color(s.text3)
                        .child(if expanded {
                            crate::i18n::t("收起 ▴")
                        } else {
                            crate::i18n::t("展开 ▾")
                        }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.updates.version_history_open =
                        if this.updates.version_history_open == Some(release.version) {
                            None
                        } else {
                            Some(release.version)
                        };
                    cx.notify();
                }));
            let mut item = v_flex()
                .id(format!("set:ver:{}", release.version))
                .w_full()
                .min_w(px(0.))
                .child(header);
            if expanded {
                item = item.child(
                    v_flex()
                        .w_full()
                        .min_w(px(0.))
                        .px(px(12.))
                        .pb(px(10.))
                        .gap(px(5.))
                        .children(release.highlights.iter().map(|highlight| {
                            h_flex()
                                .w_full()
                                .min_w(px(0.))
                                .items_start()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(12.))
                                        .line_height(relative(1.45))
                                        .text_color(s.text3)
                                        .child("·"),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .gap(px(1.))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w(px(0.))
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(s.text2)
                                                .child(crate::i18n::t(highlight.title)),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w(px(0.))
                                                .text_size(px(11.))
                                                .line_height(relative(1.45))
                                                .text_color(s.text3)
                                                .child(crate::i18n::t(highlight.detail)),
                                        ),
                                )
                        })),
                );
            }
            history_items.push(div().w_full().min_w(px(0.)).child(item));
        }
        let history_section = section(crate::i18n::t("版本历史"), s, history_items);

        v_flex()
            .gap(px(SECTION_GAP))
            .child(links_section)
            .child(history_section)
    }
}
