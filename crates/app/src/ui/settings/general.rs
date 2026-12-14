//! Settings general.

use super::*;

impl AppView {
    pub(super) fn render_settings_general(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current_theme = self.theme_pref;
        let current_space = self.space;

        // 1. 主题模式（无槽文字轻选：只有当前项一层极轻蓝底，平时全透明）
        let mut theme_seg = ghost_seg();
        #[cfg(feature = "devtools")]
        {
            theme_seg = theme_seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_theme_seg.clone(),
            ));
        }
        for (label, pref, id) in [
            ("浅色", ThemePref::Light, "set:theme:light"),
            ("深色", ThemePref::Dark, "set:theme:dark"),
            ("跟随系统", ThemePref::System, "set:theme:system"),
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

        let theme_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(12.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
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
                                    .child("主题外观"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("切换浅色、深色或自动跟随系统"),
                            ),
                    )
                    .child(theme_seg.flex_shrink_0()),
            )
            // 透明玻璃效果：macOS 原生液态玻璃的用户开关
            .child(sep(&p))
            .child(
                h_flex()
                    .id("set:general:glass")
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .cursor_pointer()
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
                                    .child("透明玻璃效果"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(if crate::palette::platform_glass_supported() {
                                        "开启时侧栏透出桌面背景；关闭后整个窗口使用纯净不透明底色"
                                    } else {
                                        "当前系统不支持原生液态玻璃，窗口始终使用纯净不透明底色"
                                    }),
                            ),
                    )
                    .child(toggle_switch(&p, self.settings.translucent_glass))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        let next = !this.settings.translucent_glass;
                        this.set_translucent_glass(next, window, cx);
                    })),
            )
            .child(sep(&p))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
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
                                    .child("工作空间"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("重启后默认进入的模块（与侧栏切换同步）"),
                            ),
                    )
                    .child({
                        // 无槽文字轻选：与侧栏空间切换同源，但这里不铺立体凹槽。
                        let mut seg = ghost_seg().flex_shrink_0();
                        #[cfg(feature = "devtools")]
                        {
                            seg = seg.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.settings_space_seg.clone(),
                            ));
                        }
                        for (label, sp, id) in [
                            ("剪藏", AppSpace::Clips, "set:space:clips"),
                            ("图像", AppSpace::Gallery, "set:space:gallery"),
                        ] {
                            let active = current_space == sp;
                            let hover = self.hover_value(id);
                            seg = seg.child(
                                ghost_seg_option(&p, id, label, active, hover)
                                    .on_hover(cx.listener(
                                        move |this, h: &bool, _, cx| {
                                            this.set_hover_target(id, if *h { 1. } else { 0. });
                                            cx.notify();
                                        },
                                    ))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, w, cx| {
                                            this.set_space(sp, w, cx);
                                        },
                                    )),
                            );
                        }
                        let _ = window;
                        seg
                    }),
            );

        let reset_hover = self.hover_value("set:layout:reset");
        let layout_card = h_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .items_center()
            .justify_between()
            .gap(px(12.))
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
                            .child("分栏宽度"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(if (self.chrome.sidebar_w - crate::SIDEBAR_W).abs() > 0.5
                                || (self.chrome.clip_feed_w - crate::CLIP_FEED_W).abs() > 0.5
                            {
                                "已自定义宽度"
                            } else {
                                "默认宽度"
                            }),
                    ),
            )
            .child(
                text_button(&p, "set:layout:reset", TextButtonKind::Secondary, reset_hover)
                    .flex_shrink_0()
                    .h(px(28.))
                    .px(px(11.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .child("恢复默认宽度")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:layout:reset", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.reset_pane_widths(cx);
                    })),
            );

        v_flex()
            .gap(px(10.))
            .child(theme_card)
            .child(layout_card)
            .child(self.render_hotkey_card(cx))
            .child(self.render_update_card(cx))
            .child(self.render_shortcuts_entry_card(cx))
    }

    /// 全局快捷粘贴热键：开关与占用提示（不再藏在浏览器插件页）。
    pub(super) fn render_hotkey_card(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let on = self.settings.global_capture_hotkey;
        let ok = self.interaction.capture_hotkey_ok;
        let windows = crate::platform::caps().is_windows;
        let desc = if !windows {
            "当前系统暂不支持全局捕获热键；可以先复制图片，再在 Fullfold 里按 ⌘V 导入"
        } else if !ok {
            "Ctrl+Alt+V 已被其他应用占用，暂时不可用；关闭占用它的应用并重启 Fullfold 即可恢复"
        } else if on {
            "在任何应用里按 Ctrl+Alt+V，把剪贴板里的图片直接收进储存库收件箱（下次启动生效）"
        } else {
            "已关闭；仍可在 Fullfold 里直接 ⌘V / Ctrl+V 粘贴导入"
        };
        v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(2.))
            .child(
                h_flex()
                    .id("set:general:hotkey")
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .when(windows, |d| d.cursor_pointer())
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
                                    .child("全局快捷粘贴"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(relative(1.5))
                                    .text_color(if wins_hotkey_warning(windows, ok, on) {
                                        hsla(38. / 360., 0.85, 0.42, 1.)
                                    } else {
                                        p.text_tertiary
                                    })
                                    .child(desc),
                            ),
                    )
                    .child(toggle_switch(&p, on && windows))
                    .when(windows, |d| {
                        d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.settings.global_capture_hotkey =
                                !this.settings.global_capture_hotkey;
                            this.save_preferences();
                            this.show_notice("全局快捷粘贴设置已保存，下次启动生效".into());
                            cx.notify();
                        }))
                    }),
            )
    }

    /// 「外观与通用」底部：一个克制的「查看键盘快捷键」入口。
    pub(super) fn render_shortcuts_entry_card(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let hover = self.hover_value("set:shortcuts:open");
        h_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .items_center()
            .justify_between()
            .gap(px(12.))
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
                            .child("键盘快捷键"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child("整理流、视图与阅读区的全部快捷键；随时按 ? 呼出"),
                    ),
            )
            .child(
                text_button(&p, "set:shortcuts:open", TextButtonKind::Secondary, hover)
                    .flex_shrink_0()
                    .h(px(28.))
                    .px(px(11.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .child("查看键盘快捷键")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:shortcuts:open", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_settings();
                        this.open_shortcuts(window, cx);
                    })),
            )
    }

    // ---------- 软件更新卡片（版本号 + 自动检查 + 下载校验） ----------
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
