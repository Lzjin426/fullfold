//! Settings general.

use super::*;

impl AppView {
    pub(super) fn render_settings_general(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current_theme = self.theme_pref;
        let current_space = self.space;

        // 1. 主题模式（共享滑块，accent 实底，等宽三段）
        let theme_slide = self.presentation.settings_theme_slide.value(Instant::now());
        let mut theme_seg = h_flex()
            .relative()
            .p(px(2.))
            .rounded(px(10.))
            .bg(p.raised)
            .border_1()
            .border_color(p.divider)
            .gap(px(3.));
        #[cfg(feature = "devtools")]
        {
            theme_seg = theme_seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_theme_seg.clone(),
            ));
        }
        for (ix, (label, pref, id)) in [
            ("浅色", ThemePref::Light, "set:theme:light"),
            ("深色", ThemePref::Dark, "set:theme:dark"),
            ("跟随系统", ThemePref::System, "set:theme:system"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = current_theme == pref;
            // 等宽分段：段宽取最长标签（跟随系统 4 字 48 + 两侧 12 内边距）。
            // flex_1 在内容宽槽里不会均分（basis 0 只分配剩余空间），必须显式定宽。
            let mut tab = div()
                .id(id)
                .relative()
                .w(px(72.))
                .h(px(26.))
                .rounded(px(crate::palette::concentric_radius(10.0, 2.0)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(seg_label_tint(
                    hsla(0., 0., 1., 1.),
                    p.text_secondary,
                    ix,
                    theme_slide,
                    3,
                ));
            if ix == 0 {
                tab = tab.child(seg_slide_thumb_styled(
                    &p,
                    SegThumbStyle::Accent,
                    theme_slide,
                    3,
                    3.0,
                    10.0,
                ));
            }
            tab = tab.child(label).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_theme_pref(pref, cx);
            }));
            theme_seg = theme_seg.child(tab);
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
                    .child(
                        v_flex()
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
                    .child(theme_seg),
            )
            // 透明玻璃效果：macOS 原生液态玻璃的用户开关
            .child(sep(&p))
            .child(
                h_flex()
                    .id("set:general:glass")
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .child(
                        v_flex()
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
                    .child(
                        v_flex()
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
                        // 共享滑块（accent 实底，等宽两段）：与侧栏空间切换同源。
                        let space_slide = self.presentation.settings_space_slide.value(Instant::now());
                        let mut seg = h_flex()
                            .relative()
                            .p(px(2.))
                            .rounded(px(10.))
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.divider)
                            .gap(px(3.));
                        #[cfg(feature = "devtools")]
                        {
                            seg = seg.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.settings_space_seg.clone(),
                            ));
                        }
                        for (ix, (label, sp, id)) in [
                            ("剪藏", AppSpace::Clips, "set:space:clips"),
                            ("图像", AppSpace::Gallery, "set:space:gallery"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let active = current_space == sp;
                            let mut tab = div()
                                .id(id)
                                .relative()
                                .w(px(52.))
                                .h(px(26.))
                                .rounded(px(crate::palette::concentric_radius(10.0, 2.0)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(if active {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(seg_label_tint(
                                    hsla(0., 0., 1., 1.),
                                    p.text_secondary,
                                    ix,
                                    space_slide,
                                    2,
                                ));
                            if ix == 0 {
                                tab = tab.child(seg_slide_thumb_styled(
                                    &p,
                                    SegThumbStyle::Accent,
                                    space_slide,
                                    2,
                                    3.0,
                                    10.0,
                                ));
                            }
                            tab = tab.child(label).on_click(cx.listener(
                                move |this, _: &ClickEvent, w, cx| {
                                    this.set_space(sp, w, cx);
                                },
                            ));
                            seg = seg.child(tab);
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
            .child(
                v_flex()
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
            .child(
                v_flex()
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
