//! Fullfold 统一「设置」弹窗（`⌘,` 或侧栏左下角 ⚙ 按钮打开）：
//! - 浏览器扩展：本地桥状态、6 位配对码、有效倒计时、一键复制/重新生成、打开扩展目录
//! - 外观与通用：浅色 / 深色 / 跟随系统、默认打开空间、重置分栏宽度
//! - 阅读器：字号、行距、版心宽度 + 即时排版预览
//! - 连接：Quiet.md CLI 状态与默认导出偏好 + 当前 Fullfold 库目录与切换

use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{alpha_mul, transparent};
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, ThemePref};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    Extension,
    General,
    Reader,
    Connections,
}

impl SettingsTab {
    fn label(self) -> &'static str {
        match self {
            SettingsTab::Extension => "浏览器扩展",
            SettingsTab::General => "外观与通用",
            SettingsTab::Reader => "阅读器",
            SettingsTab::Connections => "连接",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::Extension => "连接 Chrome / Edge / Arc 扩展，捕获网页文章与防盗链图片",
            SettingsTab::General => "调整主题外观、默认进入空间与窗口分栏",
            SettingsTab::Reader => "自定义剪藏文章的排版字号、行距与阅读版心宽度",
            SettingsTab::Connections => "管理 Quiet.md 富文本导出连接与本地 Fullfold 数据库",
        }
    }

    fn icon(self) -> IconName {
        match self {
            SettingsTab::Extension => IconName::Globe,
            SettingsTab::General => IconName::Sun,
            SettingsTab::Reader => IconName::BookOpen,
            SettingsTab::Connections => IconName::Send,
        }
    }
}

const SETTINGS_TABS: [SettingsTab; 4] = [
    SettingsTab::Extension,
    SettingsTab::General,
    SettingsTab::Reader,
    SettingsTab::Connections,
];

fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

fn find_extension_dist_dir() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(5) {
            roots.push(anc.to_path_buf());
        }
    }
    for root in &roots {
        let dist = root.join("extension").join("dist");
        if dist.is_dir() {
            return Some(dist);
        }
    }
    for root in &roots {
        let ext = root.join("extension");
        if ext.is_dir() {
            return Some(ext);
        }
    }
    None
}

impl AppView {
    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.popup = None;
        self.pair_open = false;
        let entering_ext = tab == SettingsTab::Extension && self.settings_tab != Some(SettingsTab::Extension);
        if entering_ext {
            if let Some(handle) = &self.bridge {
                handle.refresh_pair_code();
            }
            self.pair_conn_at = None;
        }
        self.settings_tab = Some(tab);
        cx.notify();
    }

    pub fn close_settings(&mut self) {
        if let Some(tab) = self.settings_tab.take() {
            if tab == SettingsTab::Extension {
                if let Some(handle) = &self.bridge {
                    handle.refresh_pair_code();
                }
            }
        }
    }

    pub fn render_settings_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let active_tab = self.settings_tab?;
        let p = self.palette;

        // 定期刷新扩展连接状态（每 800ms）
        let now = Instant::now();
        let stale = self
            .pair_conn_at
            .map(|at| now.duration_since(at).as_millis() > 800)
            .unwrap_or(true);
        if stale {
            self.pair_connected = self.pair_connected_now();
            self.pair_conn_at = Some(now);
        }
        let connected = self.pair_connected;

        // 左侧导航栏
        let mut nav_col = v_flex()
            .w(px(172.))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(4.))
            .child(
                h_flex()
                    .h(px(30.))
                    .px(px(8.))
                    .mb(px(6.))
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("设置"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child("⌘,"),
                    ),
            );

        for tab in SETTINGS_TABS {
            let is_active = tab == active_tab;
            let key = match tab {
                SettingsTab::Extension => "set:tab:ext",
                SettingsTab::General => "set:tab:gen",
                SettingsTab::Reader => "set:tab:reader",
                SettingsTab::Connections => "set:tab:conn",
            };
            let hover = self.hover_value(key);
            let bg = if is_active {
                p.active
            } else {
                alpha_mul(p.hover, hover)
            };
            let fg = if is_active { p.text } else { p.text_secondary };
            let ic = if is_active { p.accent } else { p.text_tertiary };

            let mut row = h_flex()
                .id(key)
                .h(px(32.))
                .px(px(10.))
                .rounded(px(8.))
                .bg(bg)
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .child(icon_el(tab.icon(), 14., ic))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(fg)
                        .child(tab.label()),
                );

            if tab == SettingsTab::Extension {
                row = row.child(
                    div()
                        .w(px(7.))
                        .h(px(7.))
                        .rounded(px(4.))
                        .bg(if connected {
                            hsla(142. / 360., 0.65, 0.45, 1.)
                        } else {
                            p.border
                        }),
                );
            }

            row = row
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_settings(tab, cx);
                }));

            nav_col = nav_col.child(row);
        }

        // 右侧正文区
        let body = match active_tab {
            SettingsTab::Extension => self.render_settings_extension(cx),
            SettingsTab::General => self.render_settings_general(window, cx),
            SettingsTab::Reader => self.render_settings_reader(cx),
            SettingsTab::Connections => self.render_settings_connections(cx),
        };

        let close_hover = self.hover_value("set:close");
        let right_pane = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(p.raised)
            .child(
                h_flex()
                    .px(px(24.))
                    .pt(px(18.))
                    .pb(px(12.))
                    .border_b_1()
                    .border_color(p.divider)
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(active_tab.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_tertiary)
                                    .child(active_tab.subtitle()),
                            ),
                    )
                    .child(
                        div()
                            .id("set:close")
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(7.))
                            .bg(alpha_mul(p.hover, close_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 14., p.text_secondary))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:close", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_settings();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("set:body-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scrollbar()
                    .px(px(24.))
                    .py(px(18.))
                    .gap(px(14.))
                    .child(body),
            );

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_settings();
                        cx.notify();
                    }),
                )
                .child(div().absolute().inset_0().bg(hsla(0., 0., 0.04, 0.48)))
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(
                            h_flex()
                                .relative()
                                .w(px(668.))
                                .h(px(472.))
                                .rounded(px(16.))
                                .overflow_hidden()
                                .bg(p.raised)
                                .border_1()
                                .border_color(p.border)
                                .shadow(popup_shadow(p.is_dark))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(nav_col)
                                .child(right_pane),
                        ),
                ),
        )
    }

    // ---------- Tab 1: 浏览器扩展 ----------

    fn render_settings_extension(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let connected = self.pair_connected;
        let bridge_addr = self.bridge.as_ref().map(|h| h.addr().to_string());
        let bridge_error = self.bridge_error.clone();

        let (code, expires_left, used) = match &self.bridge {
            Some(handle) => {
                let snap = handle.pair_code();
                (Some(snap.code), snap.expires_in.as_secs(), snap.used)
            }
            None => (None, 0, false),
        };
        let code_display = code
            .as_deref()
            .map(|c| {
                if c.len() == 6 {
                    format!("{} {}", &c[..3], &c[3..])
                } else {
                    c.to_string()
                }
            })
            .unwrap_or_else(|| "------".to_string());
        let countdown = if used {
            "配对码已使用，重新生成可配对其他浏览器".to_string()
        } else if expires_left == 0 {
            "配对码已过期，请重新生成".to_string()
        } else {
            format!("有效期剩余 {}:{:02}", expires_left / 60, expires_left % 60)
        };

        let status_dot = if bridge_addr.is_some() {
            hsla(142. / 360., 0.65, 0.45, 1.)
        } else {
            hsla(38. / 360., 0.85, 0.50, 1.)
        };

        let status_card = v_flex()
            .rounded(px(11.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(8.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().w(px(8.)).h(px(8.)).rounded(px(4.)).bg(status_dot))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(match &bridge_addr {
                                        Some(addr) => format!("本地桥接运行中 · {addr}"),
                                        None => "本地桥接未启动".to_string(),
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(99.))
                            .bg(if connected {
                                hsla(142. / 360., 0.55, 0.45, 0.16)
                            } else {
                                p.hover
                            })
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if connected {
                                hsla(142. / 360., 0.65, 0.36, 1.)
                            } else {
                                p.text_secondary
                            })
                            .child(if connected { "已配对扩展" } else { "待配对" }),
                    ),
            )
            .when_some(bridge_error, |d, err| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(0., 0.72, 0.52, 1.))
                        .child(err),
                )
            });

        let copy_hover = self.hover_value("set:pair:copy");
        let regen_hover = self.hover_value("set:pair:regen");
        let code_for_copy = code.clone();

        let pair_card = v_flex()
            .rounded(px(11.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(16.))
            .gap(px(10.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .child("6 位配对码"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(countdown),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(code_display),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                h_flex()
                                    .id("set:pair:copy")
                                    .h(px(30.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .bg(if copy_hover > 0.01 {
                                        alpha_mul(p.accent, 0.9)
                                    } else {
                                        p.accent
                                    })
                                    .items_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .child(icon_el(IconName::Copy, 13., hsla(0., 0., 1., 1.)))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(hsla(0., 0., 1., 1.))
                                            .child("复制"),
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:pair:copy",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if let Some(c) = &code_for_copy {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                c.clone(),
                                            ));
                                            this.show_notice("已复制 6 位配对码".into());
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                h_flex()
                                    .id("set:pair:regen")
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(8.))
                                    .bg(if regen_hover > 0.01 { p.hover } else { p.raised })
                                    .border_1()
                                    .border_color(p.border)
                                    .items_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .child(icon_el(IconName::RotateCcw, 12.5, p.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(p.text)
                                            .child("重新生成"),
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:pair:regen",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if let Some(handle) = &this.bridge {
                                            handle.refresh_pair_code();
                                            this.pair_conn_at = None;
                                            this.show_notice("已刷新配对码".into());
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            );

        let ext_dir = find_extension_dist_dir();
        let ext_open_hover = self.hover_value("set:ext:open-dir");
        let ext_dir_for_click = ext_dir.clone();

        let guide_card = v_flex()
            .rounded(px(11.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(8.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("在浏览器中配对步骤"),
                    )
                    .when(ext_dir.is_some(), |d| {
                        d.child(
                            h_flex()
                                .id("set:ext:open-dir")
                                .h(px(26.))
                                .px(px(9.))
                                .rounded(px(7.))
                                .bg(if ext_open_hover > 0.01 {
                                    p.hover
                                } else {
                                    p.raised
                                })
                                .border_1()
                                .border_color(p.border)
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .child(icon_el(IconName::FolderOpen, 12., p.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_secondary)
                                        .child("打开扩展目录"),
                                )
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:ext:open-dir",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                                    if let Some(dir) = &ext_dir_for_click {
                                        reveal_in_file_manager(dir);
                                    }
                                })),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap(px(4.))
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .child("1. 在 Chrome / Edge / Arc 打开 chrome://extensions 并开启「开发者模式」。")
                    .child("2. 点击「加载已解压的扩展程序」，选择本项目的 extension/dist 目录。")
                    .child("3. 点击工具栏中的「Fullfold捕获」图标，粘贴上方 6 位配对码即可完成连接。"),
            );

        v_flex()
            .gap(px(12.))
            .child(status_card)
            .child(pair_card)
            .child(guide_card)
    }

    // ---------- Tab 2: 外观与通用 ----------

    fn render_settings_general(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current_theme = self.theme_pref;
        let current_space = self.space;
        let sb_w = self.sidebar_w.round() as i32;
        let feed_w = self.clip_feed_w.round() as i32;

        // 1. 主题模式
        let mut theme_seg = h_flex()
            .p(px(3.))
            .rounded(px(9.))
            .bg(p.raised)
            .border_1()
            .border_color(p.divider)
            .gap(px(3.));

        for (label, pref, id) in [
            ("浅色", ThemePref::Light, "set:theme:light"),
            ("深色", ThemePref::Dark, "set:theme:dark"),
            ("跟随系统", ThemePref::System, "set:theme:system"),
        ] {
            let active = current_theme == pref;
            theme_seg = theme_seg.child(
                div()
                    .id(id)
                    .px(px(12.))
                    .h(px(26.))
                    .rounded(px(6.))
                    .bg(if active { p.accent } else { transparent() })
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
                    .text_color(if active {
                        hsla(0., 0., 1., 1.)
                    } else {
                        p.text_secondary
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_theme_pref(pref, cx);
                    })),
            );
        }

        let theme_card = v_flex()
            .rounded(px(11.))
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
                        let mut seg = h_flex()
                            .p(px(3.))
                            .rounded(px(9.))
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.divider)
                            .gap(px(3.));
                        for (label, sp, id) in [
                            ("剪藏", AppSpace::Clips, "set:space:clips"),
                            ("图库", AppSpace::Gallery, "set:space:gallery"),
                        ] {
                            let active = current_space == sp;
                            seg = seg.child(
                                div()
                                    .id(id)
                                    .px(px(14.))
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .bg(if active { p.accent } else { transparent() })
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
                                    .text_color(if active {
                                        hsla(0., 0., 1., 1.)
                                    } else {
                                        p.text_secondary
                                    })
                                    .child(label)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                                        this.set_space(sp, w, cx);
                                    })),
                            );
                        }
                        let _ = window;
                        seg
                    }),
            );

        let reset_hover = self.hover_value("set:layout:reset");
        let layout_card = h_flex()
            .rounded(px(11.))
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
                            .child(format!("当前：侧栏 {sb_w}px · 剪藏列表 {feed_w}px")),
                    ),
            )
            .child(
                div()
                    .id("set:layout:reset")
                    .h(px(28.))
                    .px(px(11.))
                    .rounded(px(7.))
                    .bg(if reset_hover > 0.01 { p.hover } else { p.raised })
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text)
                    .child("恢复默认宽度")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:layout:reset", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.reset_pane_widths(cx);
                    })),
            );

        v_flex().gap(px(12.)).child(theme_card).child(layout_card)
    }

    // ---------- Tab 3: 阅读器 ----------

    fn render_settings_reader(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let fs = self.settings.reader_font_size.clamp(13, 22);
        let lh = self.settings.reader_line_height.clamp(145, 215);
        let rw = self.settings.reader_width.clone();

        let controls = v_flex()
            .rounded(px(11.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(12.))
            // 1. 字号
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
                                    .child("正文字号"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("调整剪藏阅读区的正文基础字号（13–22 px）"),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("set:rd:fs-dec")
                                    .w(px(28.))
                                    .h(px(26.))
                                    .rounded(px(7.))
                                    .bg(p.raised)
                                    .border_1()
                                    .border_color(p.border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_size(px(14.))
                                    .text_color(p.text)
                                    .child("−")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_font_size =
                                            this.settings.reader_font_size.saturating_sub(1).max(13);
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(46.))
                                    .flex()
                                    .justify_center()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(format!("{fs} px")),
                            )
                            .child(
                                div()
                                    .id("set:rd:fs-inc")
                                    .w(px(28.))
                                    .h(px(26.))
                                    .rounded(px(7.))
                                    .bg(p.raised)
                                    .border_1()
                                    .border_color(p.border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_size(px(14.))
                                    .text_color(p.text)
                                    .child("+")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_font_size =
                                            (this.settings.reader_font_size + 1).min(22);
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(sep(&p))
            // 2. 行距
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
                                    .child("行距"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("影响长文段落的纵向呼吸感"),
                            ),
                    )
                    .child({
                        let mut seg = h_flex()
                            .p(px(3.))
                            .rounded(px(9.))
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.divider)
                            .gap(px(3.));
                        for (label, val, id) in [
                            ("紧凑", 155u32, "set:rd:lh-155"),
                            ("舒适", 175u32, "set:rd:lh-175"),
                            ("宽松", 195u32, "set:rd:lh-195"),
                        ] {
                            let active = (lh as i32 - val as i32).abs() <= 10;
                            seg = seg.child(
                                div()
                                    .id(id)
                                    .px(px(12.))
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .bg(if active { p.accent } else { transparent() })
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .font_weight(if active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        hsla(0., 0., 1., 1.)
                                    } else {
                                        p.text_secondary
                                    })
                                    .child(label)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_line_height = val;
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            );
                        }
                        seg
                    }),
            )
            .child(sep(&p))
            // 3. 版心宽度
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
                                    .child("版心宽度"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("窄 620px · 适中 720px · 宽 880px"),
                            ),
                    )
                    .child({
                        let mut seg = h_flex()
                            .p(px(3.))
                            .rounded(px(9.))
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.divider)
                            .gap(px(3.));
                        for (label, val, id) in [
                            ("窄", "narrow", "set:rd:w-narrow"),
                            ("适中", "medium", "set:rd:w-medium"),
                            ("宽", "wide", "set:rd:w-wide"),
                        ] {
                            let active = rw == val;
                            seg = seg.child(
                                div()
                                    .id(id)
                                    .px(px(12.))
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .bg(if active { p.accent } else { transparent() })
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .font_weight(if active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        hsla(0., 0., 1., 1.)
                                    } else {
                                        p.text_secondary
                                    })
                                    .child(label)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_width = val.to_string();
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            );
                        }
                        seg
                    }),
            );

        let preview_card = v_flex()
            .rounded(px(11.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child("排版预览"),
            )
            .child(
                div()
                    .text_size(px(fs as f32))
                    .line_height(relative((lh as f32) / 100.0))
                    .text_color(p.text)
                    .child("本地优先的知识剪藏，把散落的网页文章、划词批注与视觉灵感沉淀到可控的本地文件夹中，随时检索并一键导入 Quiet.md。"),
            );

        v_flex().gap(px(12.)).child(controls).child(preview_card)
    }

    // ---------- Tab 4: 连接 ----------

    fn render_settings_connections(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let quiet_bin = crate::quiet_cli::find_quiet_bin();
        let quiet_ok = quiet_bin.is_some();
        let quiet_target = match (&self.settings.quiet_library, &self.settings.quiet_folder) {
            (Some(lib), Some(fld)) if !fld.is_empty() => Some(format!("{lib} / {fld}")),
            (Some(lib), _) => Some(lib.clone()),
            _ => None,
        };
        let include_hl = self.settings.quiet_include_highlights;
        let clear_hover = self.hover_value("set:conn:clear-quiet");

        let quiet_card = v_flex()
            .rounded(px(11.))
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
                                h_flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(
                                        div().w(px(8.)).h(px(8.)).rounded(px(4.)).bg(if quiet_ok {
                                            hsla(142. / 360., 0.65, 0.45, 1.)
                                        } else {
                                            p.border
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child("Quiet.md CLI"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(match &quiet_bin {
                                        Some(bin) => bin.display().to_string(),
                                        None => {
                                            "未检测到 quiet CLI（可在 Quiet 设置 → 连接 Agent 中安装）"
                                                .to_string()
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(99.))
                            .bg(if quiet_ok {
                                hsla(142. / 360., 0.55, 0.45, 0.16)
                            } else {
                                p.hover
                            })
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if quiet_ok {
                                hsla(142. / 360., 0.65, 0.36, 1.)
                            } else {
                                p.text_secondary
                            })
                            .child(if quiet_ok { "已就绪" } else { "未安装" }),
                    ),
            )
            .child(sep(&p))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("默认导出目标"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(
                                        quiet_target
                                            .clone()
                                            .unwrap_or_else(|| "将在下次导出到 Quiet 时自动记住".into()),
                                    ),
                            ),
                    )
                    .when(quiet_target.is_some(), |d| {
                        d.child(
                            div()
                                .id("set:conn:clear-quiet")
                                .h(px(26.))
                                .px(px(10.))
                                .rounded(px(7.))
                                .bg(if clear_hover > 0.01 { p.hover } else { p.raised })
                                .border_1()
                                .border_color(p.border)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child("清除记忆")
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:conn:clear-quiet",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.settings.quiet_library = None;
                                    this.settings.quiet_folder = None;
                                    this.save_preferences();
                                    this.show_notice("已清除默认 Quiet 导出目标".into());
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(sep(&p))
            .child(
                h_flex()
                    .id("set:conn:quiet-hl")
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
                                    .child("默认附带划词高亮与批注"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("导出到 Quiet 富文本文档时，自动在文首汇总高亮和批注"),
                            ),
                    )
                    .child(
                        div()
                            .w(px(36.))
                            .h(px(20.))
                            .rounded(px(10.))
                            .p(px(2.))
                            .bg(if include_hl { p.accent } else { p.border })
                            .flex()
                            .items_center()
                            .when(include_hl, |d| d.justify_end())
                            .child(
                                div()
                                    .w(px(16.))
                                    .h(px(16.))
                                    .rounded(px(8.))
                                    .bg(hsla(0., 0., 1., 1.)),
                            ),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.quiet_include_highlights =
                            !this.settings.quiet_include_highlights;
                        this.save_preferences();
                        cx.notify();
                    })),
            );

        // 本地 Fullfold 数据库连接
        let lib_name = self
            .lib
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "未打开库".to_string());
        let lib_root = self.lib.as_ref().map(|l| l.root.clone());
        let lib_root_display = lib_root
            .as_ref()
            .map(|r| r.display().to_string())
            .unwrap_or_else(|| "请选择或新建一个本地库目录".to_string());
        let open_lib_hover = self.hover_value("set:conn:open-lib");
        let switch_lib_hover = self.hover_value("set:conn:switch-lib");
        let lib_root_click = lib_root.clone();

        let lib_card = v_flex()
            .rounded(px(11.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(10.))
            .child(
                v_flex()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(format!("本地库 · {lib_name}")),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(lib_root_display),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .when(lib_root.is_some(), |d| {
                        d.child(
                            h_flex()
                                .id("set:conn:open-lib")
                                .h(px(28.))
                                .px(px(11.))
                                .rounded(px(7.))
                                .bg(if open_lib_hover > 0.01 {
                                    p.hover
                                } else {
                                    p.raised
                                })
                                .border_1()
                                .border_color(p.border)
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .child(icon_el(IconName::FolderOpen, 13., p.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.text)
                                        .child("在 Finder 中打开"),
                                )
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:conn:open-lib",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                                    if let Some(root) = &lib_root_click {
                                        reveal_in_file_manager(root);
                                    }
                                })),
                        )
                    })
                    .child(
                        h_flex()
                            .id("set:conn:switch-lib")
                            .h(px(28.))
                            .px(px(11.))
                            .rounded(px(7.))
                            .bg(if switch_lib_hover > 0.01 {
                                p.hover
                            } else {
                                p.raised
                            })
                            .border_1()
                            .border_color(p.border)
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .child(icon_el(IconName::Folders, 13., p.text_secondary))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.text)
                                    .child("切换 / 新建库"),
                            )
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:conn:switch-lib",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_settings();
                                this.open_welcome(true);
                                cx.notify();
                            })),
                    ),
            );

        v_flex().gap(px(12.)).child(quiet_card).child(lib_card)
    }
}
