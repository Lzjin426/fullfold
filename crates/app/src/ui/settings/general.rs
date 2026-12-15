//! Settings general.

use super::rows::*;
use super::*;
use crate::ui::select::{select_box, select_menu_overlay, select_menu_panel, select_menu_row};

/// 设置 → 通用「界面语言」下拉项：值、当前语言下的显示名（三项均可扩展）。
pub(super) fn language_options() -> [(&'static str, &'static str); 3] {
    [
        ("auto", crate::i18n::t("跟随系统")),
        ("zh-CN", crate::i18n::t("简体中文")),
        ("en", "English"),
    ]
}

/// 当前语言偏好在选择框中的显示名（未知值回退「跟随系统」）。
pub(super) fn language_label(pref: &str) -> &'static str {
    match fullfold_core::config::language::normalize_pref(pref).as_str() {
        "en" => "English",
        "zh-CN" => crate::i18n::t("简体中文"),
        _ => crate::i18n::t("跟随系统"),
    }
}

impl AppView {
    pub(super) fn render_settings_general(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let current_theme = self.theme_pref;
        let current_space = self.space;

        // 1. 主题模式：中性浅灰槽 + 白色微投影选中滑块 + 深色文字
        let mut theme_seg = neutral_seg(&s);
        #[cfg(feature = "devtools")]
        {
            theme_seg = theme_seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_theme_seg.clone(),
            ));
        }
        for (label, pref, id) in [
            (crate::i18n::t("浅色"), ThemePref::Light, "set:theme:light"),
            (crate::i18n::t("深色"), ThemePref::Dark, "set:theme:dark"),
            (crate::i18n::t("跟随系统"), ThemePref::System, "set:theme:system"),
        ] {
            let active = current_theme == pref;
            let hover = self.hover_value(id);
            theme_seg = theme_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_theme_pref(pref, cx);
                    })),
            );
        }

        let current_lang = fullfold_core::config::language::normalize_pref(&self.settings.language);
        let lang_open = self.window_controls.settings_language_open;
        let lang_select_hover = if lang_open {
            1.0
        } else {
            self.hover_value("set:lang:select")
        };
        let lang_select = select_box(&s, "set:lang:select", true, lang_select_hover)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text_strong)
                    .child(language_label(&current_lang)),
            )
            .child(icon_el(IconName::ChevronDown, 12., s.text3))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:lang:select", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.window_controls.settings_language_open =
                    !this.window_controls.settings_language_open;
                #[cfg(feature = "devtools")]
                {
                    this.dev_dirty = true;
                }
                cx.notify();
            }));
        let mut lang_control = div().relative().w(px(176.)).child(lang_select);
        #[cfg(feature = "devtools")]
        {
            lang_control = lang_control.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_lang_select.clone(),
            ));
        }
        if lang_open {
            let mut menu = select_menu_panel(&s);
            for (pref, label) in language_options() {
                let active = current_lang == pref;
                let key = format!("set:lang:opt:{pref}");
                let hover = self.hover_value(&key);
                let key_for_hover = key.clone();
                let row = select_menu_row(&s, &key, active, hover)
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active { s.text_strong } else { s.text })
                    .child(div().flex_1().min_w(px(0.)).child(label))
                    .when(active, |d| d.child(icon_el(IconName::Check, 12., s.text_strong)))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key_for_hover, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.window_controls.settings_language_open = false;
                        this.set_language_pref(pref, window, cx);
                    }));
                menu = menu.child(row);
            }
            // 真正的悬浮浮层：绝对定位脱离文档流 + deferred 顶层渲染，
            // 展开前后下方设置行 y 坐标严格不变，也不会被滚动容器裁切。
            // 优先级高于设置页的点击收起遮罩，选项点击不会被遮罩吞掉。
            lang_control = lang_control
                .child(deferred(select_menu_overlay(&s, menu)).with_priority(2));
        }
        let lang_dropdown = lang_control.id("set:lang:dropdown");

        let mut glass_row = setting_row_clickable(
            &s,
            "set:general:glass",
            crate::i18n::t("侧栏透明玻璃"),
            None,
            ink_switch(&s, self.settings.translucent_glass),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            let next = !this.settings.translucent_glass;
            this.set_translucent_glass(next, window, cx);
        }));
        #[cfg(feature = "devtools")]
        {
            glass_row = glass_row.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_glass_row.clone(),
            ));
        }

        let lang_info = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(30.))
            .items_center()
            .child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(crate::i18n::t("界面语言")),
            );
        let lang_row = setting_row_custom(&s, lang_info, lang_dropdown);

        let appearance = section(
            crate::i18n::t("外观"),
            &s,
            vec![
                setting_row(&s, crate::i18n::t("主题"), None, theme_seg),
                lang_row,
                div().child(glass_row),
            ],
        );

        // 2. 启动默认进入：同一套中性分段槽
        let mut space_seg = neutral_seg(&s);
        #[cfg(feature = "devtools")]
        {
            space_seg = space_seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_space_seg.clone(),
            ));
        }
        for (label, sp, id) in [
            (crate::i18n::t("剪藏"), AppSpace::Clips, "set:space:clips"),
            (crate::i18n::t("图像"), AppSpace::Gallery, "set:space:gallery"),
        ] {
            let active = current_space == sp;
            let hover = self.hover_value(id);
            space_seg = space_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                        this.set_space(sp, w, cx);
                    })),
            );
        }

        let reset_hover = self.hover_value("set:layout:reset");
        let reset_button = small_button(&s, "set:layout:reset", crate::i18n::t("恢复默认"), reset_hover)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:layout:reset", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.reset_pane_widths(cx);
            }));

        let workspace = section(
            crate::i18n::t("工作区"),
            &s,
            vec![
                setting_row(&s, crate::i18n::t("启动默认进入"), None, space_seg),
                setting_row(&s, crate::i18n::t("分栏宽度"), None, reset_button),
            ],
        );

        // 3. 全局快捷粘贴：仅保留必要的短提示与冲突告警
        let on = self.settings.global_capture_hotkey;
        let ok = self.interaction.capture_hotkey_ok;
        let windows = crate::platform::caps().is_windows;
        let warn = wins_hotkey_warning(windows, ok, on);
        let desc = if !windows {
            crate::i18n::t("当前系统不支持全局热键").to_string()
        } else if !ok {
            crate::i18n::t("Ctrl+Alt+V 已被占用，关闭占用应用后重启恢复").to_string()
        } else if on {
            crate::i18n::t("任意应用按 Ctrl+Alt+V 收图进收件箱").to_string()
        } else {
            crate::i18n::t("已关闭，仍可在软件内直接粘贴导入").to_string()
        };
        let mut info = row_info(&s, crate::i18n::t("全局快捷粘贴"), Some(desc));
        if warn {
            let color = warn_text(&s);
            info = v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(crate::i18n::t("全局快捷粘贴")),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(11.5))
                        .text_color(color)
                        .child(crate::i18n::t("Ctrl+Alt+V 已被占用，关闭占用应用后重启恢复")),
                );
        }
        let hotkey_row = setting_row_clickable_custom(
            &s,
            "set:general:hotkey",
            info,
            ink_switch(&s, on && windows),
        )
        .when(windows, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.settings.global_capture_hotkey = !this.settings.global_capture_hotkey;
                this.save_preferences();
                this.show_notice(crate::i18n::t("全局快捷粘贴设置已保存，下次启动生效").into());
                cx.notify();
            }))
        });

        let shortcuts_hover = self.hover_value("set:shortcuts:open");
        let shortcuts_button =
            small_button(&s, "set:shortcuts:open", crate::i18n::t("查看（?）"), shortcuts_hover)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:shortcuts:open", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_settings();
                    this.open_shortcuts(window, cx);
                }));

        let shortcuts = section(
            crate::i18n::t("快捷键"),
            &s,
            vec![
                div().child(hotkey_row),
                setting_row(&s, crate::i18n::t("全部快捷键"), None, shortcuts_button),
            ],
        );

        let _ = window;
        v_flex().gap(px(22.)).child(appearance).child(workspace).child(shortcuts)
    }
}

/// 全局热键提示是否需要警示色：Windows 且已开启但注册失败（被占用）。
fn wins_hotkey_warning(windows: bool, registered_ok: bool, enabled: bool) -> bool {
    windows && enabled && !registered_ok
}

#[cfg(test)]
mod hotkey_hint_tests {
    use super::{language_label, language_options, wins_hotkey_warning};

    #[test]
    fn conflict_warning_only_when_enabled_and_failed_on_windows() {
        assert!(wins_hotkey_warning(true, false, true));
        assert!(!wins_hotkey_warning(true, true, true));
        assert!(!wins_hotkey_warning(true, false, false));
        assert!(!wins_hotkey_warning(false, false, true));
    }

    #[test]
    fn language_dropdown_lists_all_supported_prefs() {
        let options = language_options();
        assert_eq!(options.map(|(pref, _)| pref), ["auto", "zh-CN", "en"]);
        assert!(options.iter().all(|(_, label)| !label.trim().is_empty()));
        assert_eq!(language_label("zh_cn"), options[1].1);
        assert_eq!(language_label("en-US"), options[2].1);
        assert!(!language_label("unknown").trim().is_empty());
    }
}
