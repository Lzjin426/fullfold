//! 设置 › 翻译与 AI：阅读与导出偏好、缓存占用与清理二次确认。

use fullfold_core::translate::TARGET_LANGUAGES;

use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn render_translation_prefs(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let settings = self.settings.translation.clone();
        // ---------- 分组 2：阅读与导出偏好 ----------
        let lang = fullfold_core::translate::normalize_target_lang(&settings.target_lang);
        let lang_options = TARGET_LANGUAGES
            .iter()
            .map(|(code, label)| {
                (
                    code.to_string(),
                    format!("{label} · {code}"),
                    *code == lang,
                )
            })
            .collect();
        let lang_dd = self.select_dropdown(
            &s,
            "lang",
            "set:tr:lang",
            fullfold_core::translate::target_lang_label(&lang).to_string(),
            self.translation.lang_dropdown_open,
            lang_options,
            cx,
        );
        let lang_row = setting_row(&s, crate::i18n::t("目标语言"), None, lang_dd);

        let default_mode = if settings.default_mode == "translation" {
            "translation"
        } else {
            "bilingual"
        };
        let mut mode_seg = neutral_seg(&s);
        for (val, label, id) in [
            ("original", crate::i18n::t("原文"), "set:tr:mode:orig"),
            ("bilingual", crate::i18n::t("双语"), "set:tr:mode:bi"),
            ("translation", crate::i18n::t("仅译文"), "set:tr:mode:only"),
        ] {
            let active = default_mode == val;
            let hover = self.hover_value(id);
            mode_seg = mode_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.update_translation_settings(
                            |t| t.default_mode = val.to_string(),
                            cx,
                        );
                        if let Some(tr) = &mut this.clip_reader {
                            let _ = tr;
                        }
                    })),
            );
        }
        let mode_row = setting_row(&s, crate::i18n::t("默认显示方式"), None, mode_seg);

        let mut style_seg = neutral_seg(&s);
        for (val, label, id) in [
            ("secondary", crate::i18n::t("淡雅副色"), "set:tr:style:secondary"),
            ("same", crate::i18n::t("与原文同色"), "set:tr:style:same"),
        ] {
            let active = settings.text_style == val;
            let hover = self.hover_value(id);
            style_seg = style_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.update_translation_settings(
                            |t| t.text_style = val.to_string(),
                            cx,
                        );
                        this.translation_rebuild_display(cx);
                    })),
            );
        }
        let style_row = setting_row(&s, crate::i18n::t("译文样式"), None, style_seg);

        let auto_row = setting_row_clickable(
            &s,
            "set:tr:auto",
            crate::i18n::t("打开外文剪藏时自动翻译"),
            Some(crate::i18n::t("默认关闭；开启后仅对外文正文自动发起，已缓存段落离线秒开").to_string()),
            ink_switch(&s, settings.auto_translate),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let next = !this.settings.translation.auto_translate;
            this.update_translation_settings(|t| t.auto_translate = next, cx);
        }));
        let export_row = setting_row_clickable(
            &s,
            "set:tr:export",
            crate::i18n::t("导出时附带双语"),
            Some(crate::i18n::t("Markdown / Quiet / Obsidian 导出仅附带已缓存译文；关闭时输出与原版一致").to_string()),
            ink_switch(&s, settings.export_bilingual),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let next = !this.settings.translation.export_bilingual;
            this.update_translation_settings(|t| t.export_bilingual = next, cx);
        }));

        let usage_text = match self.translation.cache_usage {
            Some(bytes) => crate::i18n::tf(
                "本地译文缓存占用：{size}（可随时清理并重建，不影响原文与标注）",
                &[
                    ("size", crate::state::translation::format_bytes(bytes)),
                ],
            ),
            None => crate::i18n::t("本地译文缓存占用读取中…").to_string(),
        };
        let cache_row: Div = if self.translation.cache_confirm {
            let cancel_hover = self.hover_value("set:tr:cache-cancel");
            let clear_hover = self.hover_value("set:tr:cache-clear");
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(9.))
                .py(px(9.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text_strong)
                                .child(crate::i18n::t("确认清理全部译文缓存？")),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(crate::i18n::t("仅清空独立译文缓存，原文、标注与设置不受影响")),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(6.))
                        .child(
                            small_button(
                                &s,
                                "set:tr:cache-cancel",
                                crate::i18n::t("取消"),
                                cancel_hover,
                            )
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:tr:cache-cancel", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.translation.cache_confirm = false;
                                cx.notify();
                            })),
                        )
                        .child(
                            button_shell(
                                &s,
                                "set:tr:cache-clear",
                                SettingsButtonKind::Danger,
                                clear_hover,
                                true,
                            )
                            .child(crate::i18n::t("确认清理"))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:tr:cache-clear", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.translation_clear_cache();
                                cx.notify();
                            })),
                        ),
                )
        } else {
            let clear_hover = self.hover_value("set:tr:cache-open");
            setting_row(
                &s,
                crate::i18n::t("清理译文缓存"),
                Some(usage_text),
                small_button(
                    &s,
                    "set:tr:cache-open",
                    crate::i18n::t("清理译文缓存"),
                    clear_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:tr:cache-open", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.translation.cache_confirm = true;
                    cx.notify();
                })),
            )
        };

        section(
            crate::i18n::t("阅读与导出"),
            &s,
            vec![
                lang_row,
                mode_row,
                style_row,
                div().child(auto_row),
                div().child(export_row),
                cache_row,
            ],
        )
    }
}
