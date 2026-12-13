//! Fullfold 统一「设置」弹窗（`⌘,` 或侧栏左下角 ⚙ 按钮打开）：
//! - 浏览器扩展：本地桥状态、6 位配对码、有效倒计时、一键复制/重新生成、打开扩展目录
//! - 外观与通用：浅色 / 深色 / 跟随系统、默认打开空间、重置分栏宽度
//! - 阅读器：字号、行距、版心宽度 + 即时排版预览
//! - 连接：Quiet.md CLI 状态与默认导出偏好 + 当前 Fullfold 库目录

use std::path::{Path, PathBuf};
use web_time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{alpha_mul, inner_border_radius, transparent, Palette};
use crate::ui::shortcuts::combo_label;
use crate::ui::widgets::*;
use crate::update::{self, State as UpdateState};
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
            SettingsTab::Connections => "管理导出目标（Quiet.md / Notion / Obsidian）、本地库与命令行 AI 接入",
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

/// 设置弹窗四处分段共享滑块的相位（段单位 `idx/(N-1)`，0..=1）：
/// 主题 浅色/深色/跟随系统 → 0/0.5/1；默认空间 剪藏/图像 → 0/1；
/// 行距/版心按三段取值换算（行距取最近档）。构造与打开设置时据此无动画落位。
pub(crate) fn settings_seg_phases(
    theme: ThemePref,
    space: AppSpace,
    line_height: u32,
    reader_width: &str,
) -> (f32, f32, f32, f32) {
    let theme = match theme {
        ThemePref::Light => 0.0,
        ThemePref::Dark => 0.5,
        ThemePref::System => 1.0,
    };
    let space = if space == AppSpace::Clips { 0.0 } else { 1.0 };
    let lh_val = line_height.clamp(145, 215) as i32;
    let lh_ix = [155i32, 175, 195]
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| (lh_val - **v).abs())
        .map(|(i, _)| i)
        .unwrap_or(0);
    let rw_ix = match reader_width {
        "narrow" => 0,
        "wide" => 2,
        _ => 1,
    };
    (theme, space, lh_ix as f32 / 2.0, rw_ix as f32 / 2.0)
}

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

/// 探测随应用分发的 `fullfold-cli`（安装包同级目录或 PATH）。
fn find_fullfold_cli() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "fullfold-cli.exe"
    } else {
        "fullfold-cli"
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for dir in path_var.split(sep) {
            if !dir.is_empty() {
                candidates.push(PathBuf::from(dir).join(exe_name));
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(exe_name));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// 预留扩展位卡片（Notion / Obsidian）：状态「即将支持」，不可配置。
fn reserved_target_card(
    p: &Palette,
    letter: &'static str,
    name: &'static str,
    desc: &'static str,
) -> Div {
    v_flex()
        .min_w(px(0.))
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(p.subtle)
        .border_1()
        .border_color(p.divider)
        .p(px(13.))
        .gap(px(6.))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(9.))
                        .child(
                            div()
                                .w(px(22.))
                                .h(px(22.))
                                .rounded(px(6.))
                                .bg(p.hover)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_secondary)
                                .child(letter),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(name),
                        ),
                )
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(p.hover)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child("即将支持"),
                ),
        )
        .child(
            div()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(px(11.))
                .text_color(p.text_tertiary)
                .child(desc),
        )
}

impl AppView {
    /// 打开设置弹窗时把四处分段滑块无动画对齐到当前偏好（跨界面改动也能跟上）。
    pub(crate) fn sync_settings_seg_slides(&mut self) {
        let (theme, space, lh, rw) = settings_seg_phases(
            self.theme_pref,
            self.space,
            self.settings.reader_line_height,
            &self.settings.reader_width,
        );
        self.settings_theme_slide.jump(theme);
        self.settings_space_slide.jump(space);
        self.settings_lh_slide.jump(lh);
        self.settings_rw_slide.jump(rw);
    }

    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        #[cfg(target_family = "wasm")]
        {
            let _ = (tab, cx);
            self.show_notice("在线试玩暂不开放设置，下载桌面端体验完整功能".to_string());
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.context_menu = None;
            self.popup = None;
            if self.settings_tab.is_none() {
                // 只从关闭态打开时复位：弹窗内切页签不打断正在进行的滑块动画。
                self.sync_settings_seg_slides();
            }
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            let entering_ext =
                tab == SettingsTab::Extension && self.settings_tab != Some(SettingsTab::Extension);
            if tab == SettingsTab::Connections
                && self.settings_tab != Some(SettingsTab::Connections)
            {
                // 每次切入连接页只探测一次 CLI，不在渲染循环里扫 PATH。
                self.quiet_bin_cache = None;
                self.cli_bin_cache = None;
                // 视频引擎同样只检测一次（本地文件检查，不联网）。
                self.request_video_engines_status();
            }
            if entering_ext {
                if let Some(handle) = &self.bridge {
                    handle.refresh_pair_code();
                }
                self.pair_conn_at = None;
            }
            self.settings_tab = Some(tab);
            cx.notify();
        }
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
            .rounded_l(px(inner_border_radius(crate::palette::RADIUS_DIALOG, 1.0)))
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
                            .child(combo_label(",", cfg!(target_os = "macos"))),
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
                            .rounded(px(crate::palette::RADIUS_CONTROL))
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
                    .py(px(14.))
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
                                .w(px(668.0f32.min((self.viewport_w - 32.0).max(320.0))))
                                .h(px(600.0f32.min((self.viewport_h - 32.0).max(320.0))))
                                .rounded(px(crate::palette::RADIUS_DIALOG))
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
        // 优先用桥的实时记录（本会话刚连接过），桥未启动时回退到启动时读到的持久化记录。
        let mut reports: Vec<fullfold_bridge::ExtensionBrowserReport> = match &self.bridge {
            Some(handle) => handle.extension_info().browsers.into_values().collect(),
            None => self.extension_reports.clone(),
        };
        reports.sort_by(|a, b| b.seen_at.cmp(&a.seen_at));
        let bundled_extension_version = crate::extension_version::bundled_version();
        // 任一浏览器落后就算旧；已更新的浏览器不能掩盖另一个。
        let outdated_browsers = crate::extension_version::outdated_browsers(
            &reports,
            bundled_extension_version,
        );
        let outdated_summary = crate::extension_version::outdated_summary(&outdated_browsers);

        // 按浏览器分组的版本列表：浏览器名 + 插件版本 + 最近连接时间，旧的标出来。
        let now = web_time::SystemTime::now();
        let browser_list = if reports.is_empty() {
            None
        } else {
            let mut list = v_flex().gap(px(2.));
            for (index, report) in reports.iter().enumerate() {
                if index > 0 {
                    list = list.child(sep(&p));
                }
                let label = crate::extension_version::browser_label(&report.browser);
                let older = crate::extension_version::should_prompt_update(
                    report.version.as_deref(),
                    bundled_extension_version,
                );
                let unknown = report.version.is_none() && bundled_extension_version.is_some();
                let stale = older || unknown;
                let version_text = match report.version.as_deref() {
                    Some(version) => format!("v{version}"),
                    None => "版本未知".to_string(),
                };
                let age = crate::extension_version::seen_age(now, report.seen_at);
                let dot = if stale {
                    hsla(38. / 360., 0.85, 0.50, 1.)
                } else {
                    hsla(142. / 360., 0.65, 0.45, 1.)
                };
                let stale_text = hsla(38. / 360., 0.85, 0.40, 1.);
                let mut row = h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(dot),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(if stale { stale_text } else { p.text_secondary })
                            .child(version_text),
                    );
                if stale {
                    row = row.child(
                        div()
                            .px(px(7.))
                            .py(px(1.))
                            .rounded(px(crate::palette::RADIUS_PILL))
                            .bg(hsla(38. / 360., 0.85, 0.50, 0.14))
                            .text_size(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(stale_text)
                            .child(if older { "需更新" } else { "可能是旧版" }),
                    );
                }
                list = list.child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .gap(px(12.))
                        .py(px(5.))
                        .child(row)
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child(format!("最近连接 {age}")),
                        ),
                );
            }
            Some(list)
        };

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
            .rounded(px(crate::palette::RADIUS_CARD))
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
                            .rounded(px(crate::palette::RADIUS_PILL))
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
            .when_some(browser_list, |d, list| {
                d.child(sep(&p))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_secondary)
                                    .child("浏览器插件"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(format!("{} 个浏览器上报过版本", reports.len())),
                            ),
                    )
                    .child(list)
            })
            .when(reports.is_empty() && connected, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child("还没有收到插件版本（旧插件可能不带版本信息）"),
                )
            })
            .when_some(bridge_error, |d, err| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(0., 0.72, 0.52, 1.))
                        .child(err),
                )
            })
            // 全局捕获快捷键被占用：原先只在 ⓘ 菜单里提示，现统一放在这里。
            .when(!self.capture_hotkey_ok, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(38. / 360., 0.85, 0.42, 1.))
                        .child("全局捕获快捷键暂不可用：Ctrl+Alt+V 被其他应用占用；关闭占用它的应用后重启 Fullfold 即可恢复。"),
                )
            });

        let update_hint_card = match bundled_extension_version {
            Some(bundled) if !outdated_browsers.is_empty() => {
                let title = match outdated_browsers.as_slice() {
                    [browser] => {
                        let label = crate::extension_version::browser_label(&browser.browser);
                        match &browser.version {
                            Some(version) => {
                                format!("{label} 插件有新版本（v{version} → v{bundled}）")
                            }
                            None => format!("{label} 里的插件可能是旧版（最新 v{bundled}）"),
                        }
                    }
                    browsers => format!(
                        "有 {} 个浏览器的插件需要更新（最新 v{bundled}）",
                        browsers.len()
                    ),
                };
                let link_hover = self.hover_value("set:ext:update-link");
                let link_color = if link_hover > 0.01 {
                    p.accent
                } else {
                    p.text_tertiary
                };
                Some(
                    v_flex()
                        .rounded(px(crate::palette::RADIUS_CARD))
                        .bg(p.subtle)
                        .border_1()
                        .border_color(p.divider)
                        .p(px(14.))
                        .gap(px(8.))
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(8.))
                                .child(icon_el(IconName::Info, 14., p.accent))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .child(title),
                                ),
                        )
                        .when(outdated_browsers.len() > 1, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_secondary)
                                    .child(outdated_summary),
                            )
                        })
                        .child(
                            v_flex()
                                .gap(px(4.))
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child("1. 去 GitHub Releases 下载 fullfold-extension-chromium-*.zip")
                                .child("2. 解压并覆盖原来加载的插件文件夹")
                                .child("3. 打开 chrome://extensions，点插件卡片上的刷新"),
                        )
                        .child(
                            h_flex()
                                .id("set:ext:update-link")
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .text_color(link_color)
                                .child(icon_el(IconName::ExternalLink, 12., link_color))
                                .child("打开 Releases 页面")
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:ext:update-link",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.bg.send(crate::bg::Job::OpenUrl(
                                        crate::whats_new::RELEASES_URL.to_string(),
                                    ));
                                    cx.notify();
                                })),
                        ),
                )
            }
            _ => None,
        };

        let copy_hover = self.hover_value("set:pair:copy");
        let regen_hover = self.hover_value("set:pair:regen");
        let code_for_copy = code.clone();

        let pair_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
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
                            .child({
                                let (_, fg, _) =
                                    text_button_style(&p, TextButtonKind::Primary, copy_hover);
                                text_button(&p, "set:pair:copy", TextButtonKind::Primary, copy_hover)
                                    .px(px(12.))
                                    .cursor_pointer()
                                    .child(icon_el(IconName::Copy, 13., fg))
                                    .child("复制")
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
                                    }))
                            })
                            .child({
                                let (_, fg, _) =
                                    text_button_style(&p, TextButtonKind::Secondary, regen_hover);
                                text_button(
                                    &p,
                                    "set:pair:regen",
                                    TextButtonKind::Secondary,
                                    regen_hover,
                                )
                                .px(px(10.))
                                .cursor_pointer()
                                .child(icon_el(IconName::RotateCcw, 12.5, fg))
                                .child("重新生成")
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
                                }))
                            }),
                    ),
            );

        let ext_dir = find_extension_dist_dir();
        let ext_open_hover = self.hover_value("set:ext:open-dir");
        let ext_dir_for_click = ext_dir.clone();

        let guide_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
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
                        let (_, fg, _) =
                            text_button_style(&p, TextButtonKind::Secondary, ext_open_hover);
                        d.child(
                            text_button(
                                &p,
                                "set:ext:open-dir",
                                TextButtonKind::Secondary,
                                ext_open_hover,
                            )
                            .h(px(26.))
                            .px(px(9.))
                            .gap(px(5.))
                            .text_size(px(11.5))
                            .cursor_pointer()
                            .child(icon_el(IconName::FolderOpen, 12., fg))
                            .child("打开扩展目录")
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

        let mut column = v_flex().gap(px(12.)).child(status_card);
        if let Some(update_card) = update_hint_card {
            column = column.child(update_card);
        }
        column.child(pair_card).child(guide_card)
    }

    // ---------- Tab 2: 外观与通用 ----------

    fn render_settings_general(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current_theme = self.theme_pref;
        let current_space = self.space;
        let sb_w = self.sidebar_w.round() as i32;
        let feed_w = self.clip_feed_w.round() as i32;

        // 1. 主题模式（共享滑块，accent 实底，等宽三段）
        let theme_slide = self.settings_theme_slide.value(Instant::now());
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
                        let space_slide = self.settings_space_slide.value(Instant::now());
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
                            .child(format!("当前：侧栏 {sb_w}px · 剪藏列表 {feed_w}px")),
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
            .child(self.render_update_card(cx))
            .child(self.render_shortcuts_entry_card(cx))
    }

    /// 「外观与通用」底部：一个克制的「查看键盘快捷键」入口。
    fn render_shortcuts_entry_card(&mut self, cx: &mut Context<Self>) -> Div {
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

    fn render_update_card(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        // 展示串：开发版带 `-dev+g<短 sha>[.dirty]`；与内置亮点匹配仍用包版本。
        let version = crate::version::display();
        let pkg_version = env!("CARGO_PKG_VERSION");
        let auto = self.settings.auto_check_updates;
        // 开发版不参与应用内更新：正式版安装包会覆盖本机开发版。
        let dev = crate::edition::current().is_dev();
        let state = self.update_state.clone();
        let check_hover = self.hover_value("set:upd:check");
        let dl_hover = self.hover_value("set:upd:download");
        let retry_hover = self.hover_value("set:upd:retry");
        let reveal_hover = self.hover_value("set:upd:reveal");
        let whatsnew_hover = self.hover_value("set:upd:whatsnew");
        let busy = state.is_busy();
        let install_failed = matches!(state, UpdateState::InstallFailed { .. });

        let green = if p.is_dark {
            hsla(142. / 360., 0.55, 0.56, 1.)
        } else {
            hsla(142. / 360., 0.65, 0.36, 1.)
        };
        let red = hsla(0., 0.72, 0.52, 1.);
        let (status_text, status_color) = match &state {
            UpdateState::Idle if dev => {
                (crate::edition::DEV_UPDATE_DISABLED.to_string(), p.text_tertiary)
            }
            UpdateState::Idle => ("尚未检查更新".to_string(), p.text_tertiary),
            UpdateState::Checking => ("正在检查更新…".to_string(), p.text_secondary),
            UpdateState::Current => (format!("已是最新版本 v{version}"), green),
            UpdateState::Available(offer) => (
                format!(
                    "发现新版本 v{} · {} · 发布说明见 GitHub",
                    offer.version,
                    offer.asset_size_label()
                ),
                p.text_secondary,
            ),
            UpdateState::Downloading {
                offer,
                received,
                total,
            } => {
                let suffix = match update::progress_percent(*received, *total) {
                    Some(percent) => format!(" · {percent}%"),
                    None => String::new(),
                };
                (
                    format!(
                        "正在下载 v{}（{}）…{suffix}",
                        offer.version,
                        offer.asset_size_label()
                    ),
                    p.text_secondary,
                )
            }
            UpdateState::Verifying { offer } => (
                format!("正在校验 v{} 的 SHA-256…", offer.version),
                p.text_secondary,
            ),
            UpdateState::Installing { version, .. } => (
                format!("正在安装 v{version}（静默安装，无需操作）…"),
                p.text_secondary,
            ),
            UpdateState::Restarting { version } => {
                (format!("v{version} 安装完成，正在重启…"), green)
            }
            UpdateState::InstallFailed {
                version, message, ..
            } => (
                format!("v{version} 自动安装未完成：{message}"),
                red,
            ),
            UpdateState::Ready { version, .. } => (
                format!("v{version} 已下载并通过 SHA-256 校验 · 请打开安装包完成安装"),
                green,
            ),
            UpdateState::Failed(err) => (err.clone(), red),
        };
        let installer = match &state {
            UpdateState::Ready { path, .. }
            | UpdateState::Installing { path, .. }
            | UpdateState::InstallFailed { path, .. } => Some(path.display().to_string()),
            _ => None,
        };
        let available = matches!(state, UpdateState::Available(_));
        // Ready = 当前运行方式不支持自动安装；InstallFailed = 自动安装失败。
        // 两者都保留「打开安装包位置」兜底，其余状态不把文件夹当默认路径。
        let revealable = matches!(
            state,
            UpdateState::Ready { .. } | UpdateState::InstallFailed { .. }
        );

        let small_button = |id: &'static str, label: &str, hover: f32, primary: bool, enabled: bool| {
            let kind = if primary {
                TextButtonKind::Primary
            } else {
                TextButtonKind::Secondary
            };
            text_button(&p, id, kind, if enabled { hover } else { 0. })
                .h(px(28.))
                .px(px(11.))
                .text_size(px(12.))
                .when(enabled, |d| d.cursor_pointer())
                // 禁用态：降为三级文字色、不响应悬停，避免「看起来还能点」。
                .when(!enabled, |d| d.text_color(p.text_tertiary))
                .child(label.to_string())
        };

        // 版本历史：Quiet 式「每版一张卡」，点开才展开该版内容，由用户自行查看。
        let mut version_cards = v_flex().gap(px(6.));
        for release in crate::whats_new::RELEASES {
            let expanded = self.version_history_open == Some(release.version);
            let is_current = release.version == pkg_version;
            version_cards = version_cards.child(
                v_flex()
                    .id(format!("set:ver:{}", release.version))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.divider)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .id(format!("set:ver:toggle:{}", release.version))
                            .h(px(40.))
                            .px(px(10.))
                            .items_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .hover(|d| d.bg(p.hover))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(format!("v{}", release.version)),
                            )
                            .when(is_current, |d| {
                                d.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(crate::palette::RADIUS_PILL))
                                        .bg(p.accent_soft)
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.accent)
                                        .child("当前版本"),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(format!("{} 项更新", release.highlights.len())),
                            )
                            .child(icon_el(
                                if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                },
                                13.,
                                p.text_tertiary,
                            ))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.version_history_open =
                                    if this.version_history_open == Some(release.version) {
                                        None
                                    } else {
                                        Some(release.version)
                                    };
                                cx.notify();
                            })),
                    )
                    .when(expanded, |d| {
                        d.child(
                            v_flex()
                                .px(px(10.))
                                .pb(px(10.))
                                .pt(px(2.))
                                .gap(px(7.))
                                .children(release.highlights.iter().map(|highlight| {
                                    v_flex()
                                        .gap(px(1.))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_secondary)
                                                .child(highlight.title),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .line_height(relative(1.5))
                                                .text_color(p.text_tertiary)
                                                .child(highlight.detail),
                                        )
                                })),
                        )
                    }),
            );
        }

        v_flex()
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
                                    .child("软件更新"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(if dev {
                                        format!(
                                            "当前版本 v{version} · 开发版（Fullfold Dev）不参与自动更新"
                                        )
                                    } else {
                                        format!(
                                            "当前版本 v{version} · 更新源 GitHub Releases · 校验 SHA-256 后自动静默安装"
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(crate::palette::RADIUS_PILL))
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.divider)
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .whitespace_nowrap()
                            .child(format!("v{version}")),
                    ),
            )
            .child(sep(&p))
            .child(
                h_flex()
                    .id("set:upd:auto")
                    .items_center()
                    .justify_between()
                    .when(!dev, |d| d.cursor_pointer())
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("启动时自动检查更新"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(if dev {
                                        "开发版固定关闭自动更新；正式版安装包不会被下载或覆盖本机".to_string()
                                    } else {
                                        "每次启动自动检查，10 分钟内不重复请求；离线或网络异常时静默跳过，不打扰阅读".to_string()
                                    }),
                            ),
                    )
                    .child(toggle_switch(&p, auto && !dev))
                    .when(!dev, |d| {
                        d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            let next = !this.settings.auto_check_updates;
                            this.set_auto_check_updates(next, cx);
                        }))
                    }),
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
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(status_color)
                                    .child(status_text),
                            )
                            .when_some(installer, |d, path| {
                                d.child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(px(10.5))
                                        .text_color(p.text_tertiary)
                                        .child(path),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(px(8.))
                            .when(!revealable && !dev, |d| {
                                d.child(
                                    small_button(
                                        "set:upd:check",
                                        if matches!(state, UpdateState::Checking) {
                                            "检查中…"
                                        } else if busy {
                                            "处理中…"
                                        } else {
                                            "检查更新"
                                        },
                                        check_hover,
                                        false,
                                        !busy,
                                    )
                                    // 忙碌时连悬停反馈一起停掉：禁用按钮不能看起来还能点。
                                    .when(!busy, |d| {
                                        d.on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target(
                                                "set:upd:check",
                                                if *h { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.check_updates(true, false, cx);
                                        }))
                                    }),
                                )
                            })
                            .when(available, |d| {
                                d.child(
                                    small_button(
                                        "set:upd:download",
                                        "下载更新",
                                        dl_hover,
                                        true,
                                        true,
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:upd:download",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.download_update(cx);
                                    })),
                                )
                            })
                            .when(install_failed, |d| {
                                d.child(
                                    small_button(
                                        "set:upd:retry",
                                        "重试安装",
                                        retry_hover,
                                        true,
                                        true,
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:upd:retry",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.retry_update_install(cx);
                                    })),
                                )
                            })
                            .when(revealable, |d| {
                                d.child(
                                    small_button(
                                        "set:upd:reveal",
                                        "打开安装包位置",
                                        reveal_hover,
                                        !install_failed,
                                        true,
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:upd:reveal",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        let path = match &this.update_state {
                                            UpdateState::Ready { path, .. }
                                            | UpdateState::InstallFailed { path, .. } => {
                                                Some(path.clone())
                                            }
                                            _ => None,
                                        };
                                        if let Some(path) = path {
                                            update::reveal_installer(&path);
                                        }
                                        cx.notify();
                                    })),
                                )
                            }),
                    ),
            )
            .child(sep(&p))
            .child(
                v_flex()
                    .gap(px(8.))
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("版本历史"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("每版一张卡，点开查看该版本更新内容"),
                            ),
                    )
                    .child(version_cards),
            )
    }

    // ---------- Tab 3: 阅读器 ----------

    fn render_settings_reader(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let fs = self.settings.reader_font_size.clamp(13, 22);
        let lh = self.settings.reader_line_height.clamp(145, 215);
        let rw = self.settings.reader_width.clone();

        let controls = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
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
                                    .rounded(px(crate::palette::RADIUS_CONTROL))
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
                                    .rounded(px(crate::palette::RADIUS_CONTROL))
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
                        // 共享滑块（accent 实底，等宽三段）。
                        let lh_slide = self.settings_lh_slide.value(Instant::now());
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
                                self.devtools_hub.rects.settings_lh_seg.clone(),
                            ));
                        }
                        for (ix, (label, val, id)) in [
                            ("紧凑", 155u32, "set:rd:lh-155"),
                            ("舒适", 175u32, "set:rd:lh-175"),
                            ("宽松", 195u32, "set:rd:lh-195"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let active = (lh as i32 - val as i32).abs() <= 10;
                            let mut tab = div()
                                .id(id)
                                .relative()
                                .w(px(48.))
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
                                    lh_slide,
                                    3,
                                ));
                            if ix == 0 {
                                tab = tab.child(seg_slide_thumb_styled(
                                    &p,
                                    SegThumbStyle::Accent,
                                    lh_slide,
                                    3,
                                    3.0,
                                    10.0,
                                ));
                            }
                            tab = tab.child(label).on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.settings.reader_line_height = val;
                                    this.settings_lh_slide.set(
                                        ix as f32 / 2.0,
                                        cx.reduce_motion(),
                                        Instant::now(),
                                    );
                                    this.save_preferences();
                                    #[cfg(feature = "devtools")]
                                    {
                                        this.dev_dirty = true;
                                    }
                                    cx.notify();
                                },
                            ));
                            seg = seg.child(tab);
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
                        // 共享滑块（accent 实底，等宽三段）。
                        let rw_slide = self.settings_rw_slide.value(Instant::now());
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
                                self.devtools_hub.rects.settings_rw_seg.clone(),
                            ));
                        }
                        for (ix, (label, val, id)) in [
                            ("窄", "narrow", "set:rd:w-narrow"),
                            ("适中", "medium", "set:rd:w-medium"),
                            ("宽", "wide", "set:rd:w-wide"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let active = rw == val;
                            let mut tab = div()
                                .id(id)
                                .relative()
                                .w(px(48.))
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
                                    rw_slide,
                                    3,
                                ));
                            if ix == 0 {
                                tab = tab.child(seg_slide_thumb_styled(
                                    &p,
                                    SegThumbStyle::Accent,
                                    rw_slide,
                                    3,
                                    3.0,
                                    10.0,
                                ));
                            }
                            tab = tab.child(label).on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.settings.reader_width = val.to_string();
                                    this.settings_rw_slide.set(
                                        ix as f32 / 2.0,
                                        cx.reduce_motion(),
                                        Instant::now(),
                                    );
                                    this.save_preferences();
                                    #[cfg(feature = "devtools")]
                                    {
                                        this.dev_dirty = true;
                                    }
                                    cx.notify();
                                },
                            ));
                            seg = seg.child(tab);
                        }
                        seg
                    }),
            );

        let preview_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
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

    // ---------- Tab 4: 连接（通用「导出与连接目标」中心） ----------

    /// Quiet CLI 探测（连接页内缓存一次，点「重新检测」才刷新）。
    fn quiet_bin_probe(&mut self) -> Option<PathBuf> {
        if self.quiet_bin_cache.is_none() {
            self.quiet_bin_cache = Some(crate::quiet_cli::find_quiet_bin());
        }
        self.quiet_bin_cache.clone().flatten()
    }

    /// 自带 `fullfold-cli` 探测（同上，避免每帧扫 PATH）。
    fn fullfold_cli_probe(&mut self) -> Option<PathBuf> {
        if self.cli_bin_cache.is_none() {
            self.cli_bin_cache = Some(find_fullfold_cli());
        }
        self.cli_bin_cache.clone().flatten()
    }

    fn render_settings_connections(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let green = hsla(142. / 360., 0.65, 0.45, 1.);
        let green_text = if p.is_dark {
            hsla(142. / 360., 0.55, 0.56, 1.)
        } else {
            hsla(142. / 360., 0.65, 0.36, 1.)
        };
        let quiet_bin = self.quiet_bin_probe();
        let quiet_ok = quiet_bin.is_some();
        let quiet_open = self.conn_quiet_open;
        let quiet_target = match (&self.settings.quiet_library, &self.settings.quiet_folder) {
            (Some(lib), Some(fld)) if !fld.is_empty() => Some(format!("{lib} / {fld}")),
            (Some(lib), _) => Some(lib.clone()),
            _ => None,
        };
        let include_hl = self.settings.quiet_include_highlights;
        let clear_hover = self.hover_value("set:conn:clear-quiet");
        let head_hover = self.hover_value("set:conn:quiet-head");

        // ---- 目标 1：Quiet.md（已内置可用，可展开配置） ----
        let quiet_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(9.))
            .child(
                h_flex()
                    .id("set:conn:quiet-head")
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, head_hover))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(
                                        div().w(px(8.)).h(px(8.)).rounded(px(4.)).bg(if quiet_ok {
                                            green
                                        } else {
                                            p.border
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child("Quiet.md"),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(1.))
                                            .rounded(px(crate::palette::RADIUS_PILL))
                                            .bg(p.accent_soft)
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.accent)
                                            .child("已内置"),
                                    ),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(match &quiet_bin {
                                        Some(bin) => format!(
                                            "Quiet CLI 已就绪 · {}",
                                            bin.display()
                                        ),
                                        None => "未检测到 quiet CLI（可在 Quiet 设置 → 连接 Agent 中安装）"
                                            .to_string(),
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(9.))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(crate::palette::RADIUS_PILL))
                                    .bg(if quiet_ok { p.accent_soft } else { p.hover })
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if quiet_ok { green_text } else { p.text_secondary })
                                    .child(if quiet_ok { "可用" } else { "未安装" }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(if quiet_open { "收起 ▴" } else { "配置 ▾" }),
                            ),
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:quiet-head", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.conn_quiet_open = !this.conn_quiet_open;
                        cx.notify();
                    })),
            )
            .when(quiet_open, |d| {
                d.child(sep(&p))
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
                                            .child(quiet_target.clone().unwrap_or_else(|| {
                                                "将在下次导出到 Quiet 时自动记住".into()
                                            })),
                                    ),
                            )
                            .when(quiet_target.is_some(), |d| {
                                d.child(
                                    text_button(
                                        &p,
                                        "set:conn:clear-quiet",
                                        TextButtonKind::Secondary,
                                        clear_hover,
                                    )
                                    .h(px(26.))
                                    .px(px(10.))
                                    .text_size(px(11.5))
                                    .cursor_pointer()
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
                                        this.show_notice(
                                            "已清除默认 Quiet 导出目标".into(),
                                        );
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
                            .child(toggle_switch(&p, include_hl))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.settings.quiet_include_highlights =
                                    !this.settings.quiet_include_highlights;
                                this.save_preferences();
                                cx.notify();
                            })),
                    )
            });

        // ---- 目标 2/3：Notion、Obsidian（预留扩展位） ----
        let notion_card = reserved_target_card(
            &p,
            "N",
            "Notion",
            "同步剪藏与批注到数据库",
        );
        let obsidian_card = reserved_target_card(
            &p,
            "O",
            "Obsidian",
            "写入本地 Markdown 笔记库",
        );

        // ---- 本地 Fullfold 图库 ----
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
        let lib_root_click = lib_root.clone();

        // 名称/路径与操作按钮同一行，保持连接中心清爽。
        let lib_card = h_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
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
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(lib_root_display),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .when(lib_root.is_some(), |d| {
                        let (_, fg, _) =
                            text_button_style(&p, TextButtonKind::Secondary, open_lib_hover);
                        d.child(
                            text_button(
                                &p,
                                "set:conn:open-lib",
                                TextButtonKind::Secondary,
                                open_lib_hover,
                            )
                            .h(px(28.))
                            .px(px(11.))
                            .gap(px(5.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .child(icon_el(IconName::FolderOpen, 13., fg))
                            .child("打开所在文件夹")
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
                    }),
            );

        // ---- AI 与命令行（第一波 fullfold-cli 的 cli_enabled 总开关） ----
        let cli_on = self.settings.cli_enabled;
        let cli_bin = self.fullfold_cli_probe();
        let copy_hover = self.hover_value("set:conn:copy-skill");
        let recheck_hover = self.hover_value("set:conn:recheck");
        let cli_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(8.))
            .child(
                h_flex()
                    .id("set:conn:cli-toggle")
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
                                    .child("命令行工具（AI 接入）"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("让 Claude Code / Codex 等 Agent 通过 fullfold-cli 直接读写本地库"),
                            ),
                    )
                    .child(toggle_switch(&p, cli_on))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = !this.settings.cli_enabled;
                        this.set_cli_enabled(next, cx);
                    })),
            )
            .child(sep(&p))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(
                                        div()
                                            .w(px(7.))
                                            .h(px(7.))
                                            .rounded(px(4.))
                                            .bg(if cli_on { green } else { p.border }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(if cli_on {
                                                green_text
                                            } else {
                                                p.text_secondary
                                            })
                                            .child(if cli_on {
                                                "当前状态：已开启，fullfold-cli 可用"
                                            } else {
                                                "当前状态：已关闭，fullfold-cli 返回退出码 5"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(10.5))
                                    .text_color(p.text_tertiary)
                                    .child(match &cli_bin {
                                        Some(bin) => format!("自带命令：{}", bin.display()),
                                        None => "自带命令：未检测到（随安装包分发）".to_string(),
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("set:conn:recheck")
                            .flex_shrink_0()
                            .h(px(22.))
                            .px(px(7.))
                            .rounded(px(6.))
                            .bg(if recheck_hover > 0.01 { p.hover } else { transparent() })
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child("重新检测")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:conn:recheck",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.quiet_bin_cache = None;
                                this.cli_bin_cache = None;
                                this.show_notice("已重新检测本地 CLI".into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.divider)
                    .p(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.))
                            .text_color(p.text_secondary)
                            .child("npx skills add Lzjin426/fullfold -g -y"),
                    )
                    .child(
                        h_flex()
                            .id("set:conn:copy-skill")
                            .h(px(24.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .bg(if copy_hover > 0.01 { p.hover } else { p.subtle })
                            .items_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .child(icon_el(IconName::Copy, 11.5, p.text_secondary))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_secondary)
                                    .child("复制技能安装指令"),
                            )
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:conn:copy-skill",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    "npx skills add Lzjin426/fullfold -g -y".to_string(),
                                ));
                                this.show_notice("已复制 AI 技能安装指令".into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.text_tertiary)
                    .child("把指令粘贴给 Agent 即可安装技能；开关与 fullfold-cli 共用同一份 settings.json。"),
            );

        let engines_card = self.render_video_engines_card(cx);

        v_flex()
            .gap(px(6.))
            .child(section_label("视频下载引擎", &p))
            .child(engines_card)
            .child(section_label("导出与连接目标", &p))
            .child(quiet_card)
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(notion_card.flex_1())
                    .child(obsidian_card.flex_1()),
            )
            .child(section_label("本地图库", &p))
            .child(lib_card)
            .child(section_label("AI 与命令行", &p))
            .child(cli_card)
    }

    /// 设置 → 连接：「视频下载引擎」卡（检测 / 引导安装 / 路径状态）。
    ///
    /// 进入页面检测一次，安装进度由后台消息就地更新；全程无轮询。
    fn render_video_engines_card(&mut self, cx: &mut Context<Self>) -> Div {
        use fullfold_core::video::EngineTool;
        let p = self.palette;
        let green = hsla(142. / 360., 0.65, 0.45, 1.);
        let green_text = if p.is_dark {
            hsla(142. / 360., 0.55, 0.56, 1.)
        } else {
            hsla(142. / 360., 0.65, 0.36, 1.)
        };
        let install_ui = self
            .video_engine_install
            .as_ref()
            .map(|ui| (ui.tool, ui.stage, ui.downloaded, ui.total));
        let detect_hover = self.hover_value("set:conn:vg-recheck");
        let open_hover = self.hover_value("set:conn:vg-open");

        let mut card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(8.))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("视频下载引擎（yt-dlp / ffmpeg）"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child("手动下载剪藏视频时使用：yt-dlp 抓取、ffmpeg 封装；只下载一次，不常驻联网。"),
                    ),
            );

        match self.video_engines.clone() {
            None => {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child("正在检测引擎安装状态…"),
                );
            }
            Some(Err(error)) => {
                card = card.child(
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.5))
                                .text_color(p.danger)
                                .child(format!("检测失败：{error}")),
                        )
                        .child(
                            div()
                                .id("set:conn:vg-recheck")
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(if detect_hover > 0.01 { p.hover } else { transparent() })
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(10.5))
                                .text_color(p.text_secondary)
                                .child("重新检测")
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:conn:vg-recheck",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.request_video_engines_status();
                                    cx.notify();
                                })),
                        ),
                );
            }
            Some(Ok(report)) => {
                for (index, row) in report.rows.iter().enumerate() {
                    if index > 0 {
                        card = card.child(sep(&p));
                    }
                    let installing = install_ui.filter(|(tool, ..)| *tool == row.tool);
                    let other_installing = install_ui.is_some() && installing.is_none();
                    let status = if let Some((_, stage, downloaded, total)) = installing {
                        match stage {
                            "verify" => "校验 SHA-256…".to_string(),
                            "extract" => "解压中…".to_string(),
                            "retry" => "网络重试中…".to_string(),
                            _ => match total.filter(|total| *total > 0) {
                                Some(total) => format!(
                                    "下载中 {} / {}",
                                    crate::video_intake::bytes_label(downloaded),
                                    crate::video_intake::bytes_label(total)
                                ),
                                None => format!(
                                    "下载中 {}",
                                    crate::video_intake::bytes_label(downloaded)
                                ),
                            },
                        }
                    } else if row.installed {
                        let version = row
                            .version
                            .as_deref()
                            .map(|version| format!(" · v{version}"))
                            .unwrap_or_default();
                        format!("已安装{version}")
                    } else {
                        let size = row
                            .bytes
                            .map(crate::video_intake::bytes_label)
                            .map(|size| format!(" · 约 {size}"))
                            .unwrap_or_default();
                        let version = row
                            .version
                            .as_deref()
                            .map(|version| format!(" · v{version}"))
                            .unwrap_or_default();
                        format!("未安装{version}{size}")
                    };
                    let path_text = row.path.as_ref().map(|path| path.display().to_string());
                    let mut action = h_flex().flex_shrink_0().items_center().gap(px(8.));
                    if let Some((_, _, downloaded, total)) = installing {
                        let percent = total
                            .filter(|total| *total > 0)
                            .map(|total| (downloaded.saturating_mul(100) / total).min(100));
                        if let Some(percent) = percent {
                            action = action.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.text_tertiary)
                                    .child(format!("{percent}%")),
                            );
                        }
                    } else if other_installing {
                        action = action.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.text_tertiary)
                                .child("等待其它引擎"),
                        );
                    } else if !row.installed {
                        let tool = row.tool;
                        let button_hover = self.hover_value(match tool {
                            EngineTool::YtDlp => "set:conn:vg-install-yt",
                            EngineTool::Ffmpeg => "set:conn:vg-install-ff",
                        });
                        let key = match tool {
                            EngineTool::YtDlp => "set:conn:vg-install-yt",
                            EngineTool::Ffmpeg => "set:conn:vg-install-ff",
                        };
                        action = action.child(
                            div()
                                .id(key)
                                .h(px(24.))
                                .px(px(9.))
                                .rounded(px(6.))
                                .bg(if button_hover > 0.01 { p.active } else { p.raised })
                                .border_1()
                                .border_color(p.border)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(p.text)
                                .child("安装")
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.start_video_engine_install(tool, cx);
                                })),
                        );
                    }
                    let mut row_el = h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(2.))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .child(
                                            div()
                                                .w(px(7.))
                                                .h(px(7.))
                                                .flex_shrink_0()
                                                .rounded(px(4.))
                                                .bg(if row.installed { green } else { p.border }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text)
                                                .child(row.tool.label()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(if row.installed {
                                                    green_text
                                                } else {
                                                    p.text_secondary
                                                })
                                                .child(status),
                                        ),
                                )
                                .when_some(path_text, |d, path| {
                                    d.child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(px(10.))
                                            .text_color(p.text_tertiary)
                                            .child(path),
                                    )
                                }),
                        )
                        .child(action);
                    card = card.child(row_el);
                    if let Some((_, stage, downloaded, total)) = installing
                        && stage == "download"
                        && let Some(total) = total.filter(|total| *total > 0)
                    {
                        card = card.child(
                            div()
                                .w_full()
                                .h(px(2.))
                                .rounded(px(1.))
                                .bg(p.hover)
                                .child(
                                    div()
                                        .h(px(2.))
                                        .rounded(px(1.))
                                        .w(relative(
                                            (downloaded.min(total) as f32 / total as f32)
                                                .clamp(0.0, 1.0),
                                        ))
                                        .bg(p.accent),
                                ),
                        );
                    }
                }
                card = card.child(sep(&p)).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(10.))
                                .text_color(p.text_tertiary)
                                .child(format!("引擎目录：{}", report.dir.display())),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("set:conn:vg-open")
                                        .h(px(22.))
                                        .px(px(7.))
                                        .rounded(px(6.))
                                        .bg(if open_hover > 0.01 {
                                            p.hover
                                        } else {
                                            transparent()
                                        })
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(px(10.5))
                                        .text_color(p.text_tertiary)
                                        .child("打开文件夹")
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target(
                                                "set:conn:vg-open",
                                                if *h { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            let dir = crate::video_extras::engines_dir();
                                            let _ = std::fs::create_dir_all(&dir);
                                            this.bg.send(crate::bg::Job::OpenPath(dir));
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("set:conn:vg-recheck")
                                        .h(px(22.))
                                        .px(px(7.))
                                        .rounded(px(6.))
                                        .bg(if detect_hover > 0.01 {
                                            p.hover
                                        } else {
                                            transparent()
                                        })
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(px(10.5))
                                        .text_color(p.text_tertiary)
                                        .child("重新检测")
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target(
                                                "set:conn:vg-recheck",
                                                if *h { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.request_video_engines_status();
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }
        }
        card
    }
}

#[cfg(test)]
mod tests {
    use super::settings_seg_phases;
    use crate::{AppSpace, ThemePref};

    #[test]
    fn settings_seg_phases_map_preferences() {
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 155, "narrow"),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(
            settings_seg_phases(ThemePref::Dark, AppSpace::Gallery, 175, "medium"),
            (0.5, 1.0, 0.5, 0.5)
        );
        assert_eq!(
            settings_seg_phases(ThemePref::System, AppSpace::Clips, 195, "wide"),
            (1.0, 0.0, 1.0, 1.0)
        );
        // 自定义行距取最近档（160→紧凑、190→宽松）；未知宽度按「适中」。
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 160, "x").2,
            0.0
        );
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 190, "x").2,
            1.0
        );
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 175, "").3,
            0.5
        );
    }
}
