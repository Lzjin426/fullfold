//! Settings general.

use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn render_settings_general(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let current_theme = self.theme_pref;
        let current_space = self.space;

        // 1. 主题模式（无槽文字轻选：只有当前项一层极轻蓝底，平时全透明）
        let mut theme_seg = ghost_seg().flex_shrink_0();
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
                ghost_seg_option(&p, id, label, active, hover)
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
        let mut lang_seg = ghost_seg().flex_shrink_0();
        for (label, pref, id) in [
            (crate::i18n::t(crate::i18n::t("跟随系统")), "auto", "set:lang:auto"),
            (crate::i18n::t("简体中文"), "zh-CN", "set:lang:zh"),
            ("English", "en", "set:lang:en"),
        ] {
            let active = current_lang == pref;
            let hover = self.hover_value(id);
            lang_seg = lang_seg.child(
                ghost_seg_option(&p, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_language_pref(pref, window, cx);
                    })),
            );
        }

        let glass_row = setting_row_clickable(
            &p,
            "set:general:glass",
            crate::i18n::t("侧栏透明玻璃"),
            None,
            toggle_switch(&p, self.settings.translucent_glass),
            false,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            let next = !this.settings.translucent_glass;
            this.set_translucent_glass(next, window, cx);
        }));

        let appearance = section(
            crate::i18n::t("外观"),
            &p,
            vec![
                setting_row(&p, crate::i18n::t("主题"), None, theme_seg, false),
                setting_row(&p, crate::i18n::t("界面语言"), None, lang_seg, false),
                div().child(glass_row),
            ],
        );

        // 2. 启动默认进入（与侧栏空间切换同源，不铺立体凹槽）
        let mut space_seg = ghost_seg().flex_shrink_0();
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
                ghost_seg_option(&p, id, label, active, hover)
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
        let reset_button = small_button(&p, "set:layout:reset", crate::i18n::t("恢复默认"), reset_hover)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:layout:reset", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.reset_pane_widths(cx);
            }));

        let workspace = section(
            crate::i18n::t("工作区"),
            &p,
            vec![
                setting_row(&p, crate::i18n::t("启动默认进入"), None, space_seg, false),
                setting_row(&p, crate::i18n::t("分栏宽度"), None, reset_button, true),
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
        let mut info = row_info(&p, crate::i18n::t("全局快捷粘贴"), Some(desc));
        if warn {
            let color = warn_text();
            info = v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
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
            &p,
            "set:general:hotkey",
            info,
            toggle_switch(&p, on && windows),
            false,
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
            small_button(&p, "set:shortcuts:open", crate::i18n::t("查看（?）"), shortcuts_hover)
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
            &p,
            vec![
                div().child(hotkey_row),
                setting_row(&p, crate::i18n::t("全部快捷键"), None, shortcuts_button, true),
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
    use super::wins_hotkey_warning;

    #[test]
    fn conflict_warning_only_when_enabled_and_failed_on_windows() {
        assert!(wins_hotkey_warning(true, false, true));
        assert!(!wins_hotkey_warning(true, true, true));
        assert!(!wins_hotkey_warning(true, false, false));
        assert!(!wins_hotkey_warning(false, false, true));
    }
}
