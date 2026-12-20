//! 设置弹窗「使用指南」页：集中提供重看首次引导与安装、常用操作速览与快捷键入口。
//!
//! 所有重看入口均保持只读与安全：不重新建库、不更改当前资料库、不修改或清除浏览器配对状态。

use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn render_settings_guide(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let s = SettingsStyle::dialog(self.palette.is_dark);
        let connected = self.pair_connected;
        let lib_summary = match self.lib.as_ref() {
            Some(info) => {
                let short = crate::ui::onboarding_new::shorten_path_for_display(&info.root);
                let status = if connected {
                    crate::i18n::t("已连接")
                } else {
                    crate::i18n::t("待配对")
                };
                format!("{} · {short} · {status}", info.name)
            }
            None => crate::i18n::t("打开资料库").to_string(),
        };

        let replay_hover = self.hover_value("set:guide:replay");
        let replay_fg = crate::palette::mix(s.text2, s.text_strong, replay_hover);
        let replay_btn = button_shell(
            &s,
            "set:guide:replay",
            SettingsButtonKind::Secondary,
            replay_hover,
            true,
        )
        .child(icon_el(IconName::BookOpen, 12., replay_fg))
        .child(crate::i18n::t("重看教程"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:guide:replay", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_settings(window, cx);
            this.open_extension_guide(true);
            this.grid_focus.focus(window, cx);
            cx.notify();
        }));

        let switch_hover = self.hover_value("set:guide:switch");
        let switch_fg = crate::palette::mix(s.text2, s.text_strong, switch_hover);
        let switch_btn = button_shell(
            &s,
            "set:guide:switch",
            SettingsButtonKind::Ghost,
            switch_hover,
            true,
        )
        .child(icon_el(IconName::Folder, 12., switch_fg))
        .child(crate::i18n::t("切换资料库"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:guide:switch", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_settings(window, cx);
            this.open_welcome(true);
            this.grid_focus.focus(window, cx);
            cx.notify();
        }));

        let ext_hover = self.hover_value("set:guide:ext");
        let ext_btn = button_shell(
            &s,
            "set:guide:ext",
            SettingsButtonKind::Ghost,
            ext_hover,
            true,
        )
        .child(crate::i18n::t("前往插件设置"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:guide:ext", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.switch_settings_tab(SettingsTab::Extension, window, cx);
        }));

        let intro_section = section(
            crate::i18n::t("引导与安装"),
            &s,
            vec![
                setting_row(
                    &s,
                    crate::i18n::t("浏览器扩展安装与配对教程"),
                    Some(
                        crate::i18n::t("查看分步安装与连接说明，不会重新建库或更改当前配对")
                            .to_string(),
                    ),
                    replay_btn,
                ),
                setting_row(
                    &s,
                    crate::i18n::t("首次建库与资料库切换"),
                    Some(
                        crate::i18n::t("所有图片与文章均以普通文件保存在本地，支持随时切换或新建")
                            .to_string(),
                    ),
                    switch_btn,
                ),
                setting_row(
                    &s,
                    crate::i18n::t("当前资料库与连接"),
                    Some(lib_summary),
                    ext_btn,
                ),
            ],
        );

        let nav_btn = |this: &Self, id: &'static str, label: &'static str| {
            let h = this.hover_value(id);
            button_shell(&s, id, SettingsButtonKind::Ghost, h, true).child(crate::i18n::t(label))
        };
        let search_btn = nav_btn(self, "set:guide:search", "打开搜索")
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:guide:search", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_settings(window, cx);
                this.open_search_panel(window, cx);
            }));
        let clips_btn = nav_btn(self, "set:guide:clips", "前往剪藏")
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:guide:clips", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_settings(window, cx);
                this.set_space(AppSpace::Clips, window, cx);
                this.grid_focus.focus(window, cx);
            }));
        let gallery_btn = nav_btn(self, "set:guide:gallery", "前往图像")
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:guide:gallery", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_settings(window, cx);
                this.set_space(AppSpace::Gallery, window, cx);
                this.grid_focus.focus(window, cx);
            }));
        let conn_btn = nav_btn(self, "set:guide:conn", "管理连接")
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:guide:conn", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.switch_settings_tab(SettingsTab::Connections, window, cx);
            }));

        let tips_section = section(
            crate::i18n::t("常用操作"),
            &s,
            vec![
                setting_row(&s, crate::i18n::t("全局搜索与筛选"), Some(crate::i18n::t("支持最近搜索、组合筛选、多选与返回原位").to_string()), search_btn),
                setting_row(&s, crate::i18n::t("阅读器与边注"), Some(crate::i18n::t("支持纯净阅读与网页快照、划词高亮、右侧边注与三目标导出").to_string()), clips_btn),
                setting_row(&s, crate::i18n::t("图库与快看"), Some(crate::i18n::t("空格键快速预览，双击进入详情，支持多选、标签与文件夹整理").to_string()), gallery_btn),
                setting_row(&s, crate::i18n::t("外部只读图库"), Some(crate::i18n::t("挂载 Quiet、Obsidian、本机文件夹、Eagle 或 iCloud 照片，原件只读不改写").to_string()), conn_btn),
            ],
        );

        let keycap = |combo: String| {
            div()
                .px(px(7.))
                .py(px(2.))
                .rounded(px(crate::palette::RADIUS_CHIP))
                .bg(self.palette.subtle)
                .border_1()
                .border_color(self.palette.divider)
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(self.palette.text_secondary)
                .child(combo)
        };
        let quick_keys = [
            (
                "全局搜索",
                crate::ui::shortcuts::command_combo_label("search.panel"),
            ),
            (
                "切换侧边栏",
                crate::ui::shortcuts::command_combo_label("panel.sidebar"),
            ),
            (
                "切换信息栏",
                crate::ui::shortcuts::command_combo_label("panel.inspector"),
            ),
            (
                "专注阅读",
                crate::ui::shortcuts::command_combo_label("reader.focus"),
            ),
            (
                "导出剪藏",
                crate::ui::shortcuts::command_combo_label("reader.share"),
            ),
            (
                "打开设置",
                crate::ui::shortcuts::command_combo_label("settings.open"),
            ),
            ("快速预览", "Space".to_string()),
        ];
        let mut keys_grid = h_flex()
            .w_full()
            .flex_wrap()
            .px(px(12.))
            .py(px(10.))
            .gap(px(12.));
        for (label, combo) in quick_keys {
            if combo.is_empty() {
                continue;
            }
            keys_grid = keys_grid.child(
                h_flex()
                    .w(px(176.))
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(s.text)
                            .child(crate::i18n::t(label)),
                    )
                    .child(keycap(combo)),
            );
        }

        let keys_hover = self.hover_value("set:guide:keys");
        let keys_fg = crate::palette::mix(s.text2, s.text_strong, keys_hover);
        let keys_btn = button_shell(
            &s,
            "set:guide:keys",
            SettingsButtonKind::Secondary,
            keys_hover,
            true,
        )
        .child(icon_el(IconName::Keyboard, 12., keys_fg))
        .child(crate::i18n::t("查看快捷键"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:guide:keys", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.switch_settings_tab(SettingsTab::Shortcuts, window, cx);
        }));

        let keys_section = section(
            crate::i18n::t("常用快捷键"),
            &s,
            vec![
                keys_grid,
                setting_row(
                    &s,
                    crate::i18n::t("键盘快捷键"),
                    Some(crate::i18n::t("按 ? 快速打开，支持搜索与自定义改键").to_string()),
                    keys_btn,
                ),
            ],
        );

        v_flex()
            .gap(px(SECTION_GAP))
            .child(intro_section)
            .child(tips_section)
            .child(keys_section)
    }
}
