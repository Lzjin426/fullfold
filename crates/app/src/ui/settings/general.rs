//! Settings general.

use super::rows::*;
use super::*;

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


fn group_section_pick(body: Div, s: &SettingsStyle) -> Div {
    v_flex().gap(px(8.)).child(group_label(crate::i18n::t("外观"), s)).child(body)
}

/// 外观预览卡片：用中性明暗小窗口示意图代替图片资源，浅色近白、深色炭灰、系统左右对半。
fn theme_preview(s: &SettingsStyle, kind: u8, active: bool, accent: Hsla) -> Div {
    let ring = if active { accent } else { crate::palette::transparent() };
    let light = crate::palette::Palette::light();
    let dark = crate::palette::Palette::dark();
    let window = |p: &crate::palette::Palette| {
        v_flex()
            .w_full()
            .h(px(86.))
            .rounded(px(6.))
            .bg(p.canvas)
            .overflow_hidden()
            .child(
                h_flex()
                    .h(px(16.))
                    .w_full()
                    .px(px(6.))
                    .gap(px(3.))
                    .items_center()
                    .child(div().w(px(4.)).h(px(4.)).rounded(px(2.)).bg(p.sidebar))
                    .child(div().w(px(4.)).h(px(4.)).rounded(px(2.)).bg(p.sidebar))
                    .child(div().w(px(4.)).h(px(4.)).rounded(px(2.)).bg(p.sidebar)),
            )
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .child(
                        v_flex()
                            .w(px(28.))
                            .h_full()
                            .bg(p.sidebar)
                            .p(px(4.))
                            .gap(px(4.))
                            .child(div().h(px(4.)).w_full().rounded(px(2.)).bg(p.active))
                            .child(div().h(px(4.)).w(px(14.)).rounded(px(2.)).bg(p.hover)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .px(px(6.))
                            .py(px(5.))
                            .gap(px(4.))
                            .child(div().h(px(5.)).w_full().rounded(px(2.)).bg(p.subtle))
                            .child(div().h(px(5.)).w(px(28.)).rounded(px(2.)).bg(p.subtle))
                            .child(div().h(px(12.)).w_full().rounded(px(3.)).bg(p.accent_soft)),
                    ),
            )
    };
    let body: AnyElement = match kind {
        0 => window(&light).into_any_element(),
        1 => window(&dark).into_any_element(),
        _ => h_flex()
            .w_full()
            .h(px(86.))
            .rounded(px(6.))
            .overflow_hidden()
            .child(div().flex_1().h_full().child(window(&light)))
            .child(div().flex_1().h_full().child(window(&dark)))
            .into_any_element(),
    };
    let _ = s;
    h_flex()
        .w_full()
        .p(px(3.))
        .rounded(px(11.))
        .border_2()
        .border_color(ring)
        .bg(s.control_bg)
        .shadow(s.group_shadow.clone())
        .child(div().flex_1().min_w(px(0.)).rounded(px(7.)).overflow_hidden().child(body))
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

        // 1. 主题模式：三张外观预览卡片（浅色 / 深色 / 跟随系统），选中态蓝色描边 + 标签圆点。
        let mut theme_pick = h_flex().gap(px(15.)).px(px(2.)).pt(px(2.));
        #[cfg(feature = "devtools")]
        {
            theme_pick = theme_pick.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_theme_seg.clone(),
            ));
        }
        let accent = p.accent;
        for (label, pref, id, preview_kind) in [
            (crate::i18n::t("浅色"), ThemePref::Light, "set:theme:light", 0u8),
            (crate::i18n::t("深色"), ThemePref::Dark, "set:theme:dark", 1u8),
            (crate::i18n::t("跟随系统"), ThemePref::System, "set:theme:system", 2u8),
        ] {
            let active = current_theme == pref;
            let hover = self.hover_value(id);
            let label_color = if active {
                s.text_strong
            } else {
                crate::palette::mix(s.text2, s.text_strong, hover)
            };
            let mut label_row = h_flex().items_center().justify_center().gap(px(6.));
            if active {
                label_row = label_row.child(
                    div()
                        .w(px(5.))
                        .h(px(5.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(accent),
                );
            }
            label_row = label_row.child(
                div()
                    .text_size(px(12.))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(label_color)
                    .child(label),
            );
            let card = v_flex()
                .id(id)
                .flex_1()
                .min_w(px(0.))
                .gap(px(10.))
                .items_center()
                .cursor_pointer()
                .child(theme_preview(&s, preview_kind, active, accent))
                .child(label_row)
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(id, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_theme_pref(pref, cx);
                }));
            theme_pick = theme_pick.child(card);
        }
        let appearance_pick = v_flex()
            .pt(px(1.))
            .pb(px(2.))
            .child(theme_pick);

        let current_lang = fullfold_core::config::language::normalize_pref(&self.settings.language);
        let lang_open = self.window_controls.settings_language_open;
        let lang_select_hover = if lang_open {
            1.0
        } else {
            self.hover_value("set:lang:select")
        };
        let lang_select = select_trigger(
            &s,
            "set:lang:select",
            language_label(&current_lang),
            lang_select_hover,
        )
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
        let mut lang_control = ControlWidth::Auto
            .apply(div().relative())
            .child(lang_select);
        #[cfg(feature = "devtools")]
        {
            lang_control = lang_control.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_lang_select.clone(),
            ));
        }
        if lang_open {
            let mut rows = Vec::new();
            for (pref, label) in language_options() {
                let active = current_lang == pref;
                let key = format!("set:lang:opt:{pref}");
                let hover = self.hover_value(&key);
                let key_for_hover = key.clone();
                let row = select_option_row(&s, &key, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key_for_hover, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.window_controls.settings_language_open = false;
                        this.set_language_pref(pref, window, cx);
                    }));
                rows.push(row);
            }
            lang_control = lang_control.child(select_popover(&s, rows));
        }
        let lang_dropdown = lang_control.id("set:lang:dropdown");

        let mut glass_row = setting_row_clickable(
            &s,
            "set:general:glass",
            crate::i18n::t("侧栏透明效果"),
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

        let lang_row = setting_row(&s, crate::i18n::t("界面语言"), None, lang_dropdown);

        let motion_row = setting_row_clickable(
            &s,
            "set:general:motion",
            crate::i18n::t("界面动效"),
            None,
            ink_switch(&s, self.settings.ui_motion),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let next = !this.settings.ui_motion;
            this.settings.ui_motion = next;
            crate::motion::set_ui_motion_enabled(next);
            if !next {
                this.sync_settings_seg_slides();
            }
            this.save_preferences();
            this.show_notice(
                crate::i18n::t(if next {
                    "已开启界面动效"
                } else {
                    "已关闭界面动效，过渡直接落位"
                })
                .into(),
            );
            cx.notify();
        }));

        let interface = section(
            crate::i18n::t("界面"),
            &s,
            vec![lang_row, div().child(glass_row), div().child(motion_row)],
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
            (crate::i18n::t("图库"), AppSpace::Gallery, "set:space:gallery"),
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
                setting_row(&s, crate::i18n::t("启动时打开"), None, space_seg),
                setting_row(&s, crate::i18n::t("分栏宽度"), None, reset_button),
            ],
        );

        let _ = window;
        v_flex()
            .gap(px(SECTION_GAP))
            .child(group_section_pick(appearance_pick, &s))
            .child(interface)
            .child(workspace)
    }
}

#[cfg(test)]
mod language_dropdown_tests {
    use super::{language_label, language_options};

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
