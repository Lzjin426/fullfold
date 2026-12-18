//! 设置 → 关于：品牌头、软件更新、相关链接与版本历史（v2 原厂视觉原语）。

use super::rows::*;
use super::*;
use std::sync::{Arc, OnceLock};
use crate::palette::alpha_mul;

/// 关于页品牌图标：编译期嵌入仓库正式图标，安装目录缺失资源文件也能显示。
const BRAND_ICON_PNG: &[u8] =
    include_bytes!("../../../../../assets/icons/fullfold-512.png");

fn brand_icon() -> Arc<Image> {
    static ICON: OnceLock<Arc<Image>> = OnceLock::new();
    ICON.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, BRAND_ICON_PNG.to_vec())))
        .clone()
}

fn status_dot(color: Hsla) -> Div {
    div().w(px(7.)).h(px(7.)).flex_shrink_0().rounded(px(4.)).bg(color)
}

fn progress_bar(s: &SettingsStyle, fraction: Option<f32>) -> Div {
    let fill = fraction.map(|f| f.clamp(0.0, 1.0)).unwrap_or(0.0);
    h_flex()
        .mt(px(5.))
        .w_full()
        .max_w(px(220.))
        .h(px(3.))
        .rounded(px(2.))
        .bg(s.divider)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fill))
                .rounded(px(2.))
                .bg(ok_text(s)),
        )
}

fn brand_header(s: &SettingsStyle, version: &str, is_dark: bool) -> Div {
    let icon_shadow = BoxShadow {
        color: hsla(0., 0., 0., if is_dark { 0.28 } else { 0.08 }),
        offset: point(px(0.), px(3.)),
        blur_radius: px(10.),
        spread_radius: px(0.),
        inset: false,
    };
    v_flex()
        .items_center()
        .pt(px(15.))
        .pb(px(26.))
        .child(
            div()
                .w(px(74.))
                .h(px(74.))
                .mb(px(10.))
                .rounded(px(18.))
                .shadow(vec![icon_shadow])
                .child(
                    img(brand_icon())
                        .size_full()
                        .rounded(px(18.))
                        .object_fit(ObjectFit::Cover),
                ),
        )
        .child(
            h_flex()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.text_strong)
                        .child("Fullfold"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(s.text2)
                        .child(format!("v{version}")),
                ),
        )
        .child(
            div()
                .mt(px(4.))
                .text_size(px(12.))
                .text_color(s.text2)
                .child(crate::i18n::t(
                    "本地优先的网页剪藏与视觉图库，无需账号，数据永远属于你的硬盘。",
                )),
        )
}

impl AppView {
    fn about_failure_detail(
        &mut self,
        s: &SettingsStyle,
        raw: String,
        detail_open: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let header = h_flex()
            .id("set:about:detail")
            .w_full()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text2)
                    .child(crate::i18n::t("查看技术详情")),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(s.text3)
                    .child(if detail_open {
                        crate::i18n::t("收起 ▴")
                    } else {
                        crate::i18n::t("展开 ▾")
                    }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.updates.toggle_failure_detail();
                cx.notify();
            }));
        let mut panel = v_flex()
            .mx(px(12.))
            .mb(px(10.))
            .px(px(10.))
            .py(px(7.))
            .gap(px(4.))
            .rounded(px(7.))
            .border_1()
            .border_color(s.divider)
            .bg(s.hover)
            .child(header);
        if detail_open {
            panel = panel.child(
                div()
                    .mt(px(2.))
                    .font_family("Consolas")
                    .text_size(px(11.))
                    .line_height(relative(1.45))
                    .text_color(s.text2)
                    .child(raw),
            );
        }
        panel
    }

    pub(super) fn render_settings_about(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        // 展示串：开发版带 `-dev+g<短 sha>[.dirty]`；与内置亮点匹配仍用包版本。
        let version = crate::version::display();
        let pkg_version = env!("CARGO_PKG_VERSION");
        let dev = crate::edition::current().is_dev();
        let state = self.updates.status.clone();
        let detail_open = self.updates.failure_detail_open;
        let failure = update::failure_view(&state, update::installer_file_exists(&state));
        let ok = ok_text(&s);
        let red = p.danger;
        let current_running = crate::i18n::tf("当前运行 v{version}", &[("version", version.clone())]);

        // ---- 1. 软件更新：状态行 + 主动作（失败态行下同底微沉可展开技术详情） ----
        let mut info = v_flex().flex_1().min_w(px(200.)).gap(px(2.));
        let mut ctl = h_flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .flex_shrink_0();
        let mut raw_detail: Option<String> = None;

        match &state {
            UpdateState::Idle if dev => {
                info = info.child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(crate::i18n::t("开发版不参与更新")),
                );
            }
            UpdateState::Idle => {
                info = info
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("尚未检查")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(current_running.clone()),
                    );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, self.hover_value("set:upd:act"), true)
                        .child(crate::i18n::t("检查更新"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.check_updates(true, false, cx);
                        })),
                );
            }
            UpdateState::Checking => {
                info = info
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("正在检查…")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(crate::i18n::t("正在连接更新服务器…")),
                    );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, 0., false)
                        .child(crate::i18n::t("检查中…")),
                );
            }
            UpdateState::Current => {
                info = info
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("已是最新版本")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(current_running),
                    );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, self.hover_value("set:upd:act"), true)
                        .child(crate::i18n::t("检查更新"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.check_updates(true, false, cx);
                        })),
                );
            }
            UpdateState::Available(offer) => {
                info = info
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(status_dot(ok))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text)
                                    .child(crate::i18n::tf(
                                        "发现新版本 v{version}（{size}）",
                                        &[
                                            ("version", offer.version.clone()),
                                            ("size", offer.asset_size_label()),
                                        ],
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(crate::i18n::t("点击后自动下载并完成更新重启")),
                    );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, self.hover_value("set:upd:act"), true)
                        .child(crate::i18n::t("立即更新"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.download_update(cx);
                        })),
                );
            }
            UpdateState::Downloading {
                offer,
                received,
                total,
            } => {
                let title = match update::progress_percent(*received, *total) {
                    Some(percent) => crate::i18n::tf(
                        "正在下载 v{version}（{percent}%）",
                        &[
                            ("version", offer.version.clone()),
                            ("percent", percent.to_string()),
                        ],
                    ),
                    None => crate::i18n::tf(
                        "正在下载 v{version}",
                        &[("version", offer.version.clone())],
                    ),
                };
                info = info
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(title),
                    )
                    .when(*received > 0, |col| {
                        let sub = match total.filter(|t| *t > 0) {
                            Some(t) => crate::i18n::tf(
                                "{received} / {total} · 取消后保留断点",
                                &[
                                    ("received", crate::video_intake::bytes_label(*received)),
                                    ("total", crate::video_intake::bytes_label(t)),
                                ],
                            ),
                            None => crate::video_intake::bytes_label(*received),
                        };
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(s.text2)
                                .child(sub),
                        )
                    })
                    .child(progress_bar(
                        &s,
                        update::download_progress(*received, *total),
                    ));
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Secondary, self.hover_value("set:upd:act"), true)
                        .child(crate::i18n::t("取消"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cancel_update_download(cx);
                        })),
                );
            }
            UpdateState::Verifying { offer } => {
                info = info
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::tf(
                                "正在校验 v{version} 的安装包…",
                                &[("version", offer.version.clone())],
                            )),
                    )
                    .child(progress_bar(&s, Some(1.0)));
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Secondary, self.hover_value("set:upd:act"), true)
                        .child(crate::i18n::t("取消"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cancel_update_download(cx);
                        })),
                );
            }
            UpdateState::Installing { version, .. } => {
                info = info.child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(crate::i18n::tf(
                            "正在安装 v{version}…",
                            &[("version", version.clone())],
                        )),
                );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, 0., false)
                        .child(crate::i18n::t("处理中…")),
                );
            }
            UpdateState::Restarting { version } => {
                info = info.child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(crate::i18n::tf(
                            "v{version} 安装完成，正在重启…",
                            &[("version", version.clone())],
                        )),
                );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, 0., false)
                        .child(crate::i18n::t("处理中…")),
                );
            }
            UpdateState::Staged { version, .. } => {
                info = info
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(status_dot(ok))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text)
                                    .child(crate::i18n::tf(
                                        "v{version} 已下载完成，等待安装并重启",
                                        &[("version", version.clone())],
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(crate::i18n::t("点击即可静默替换并重启")),
                    );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, self.hover_value("set:upd:act"), true)
                        .child(crate::i18n::t("立即重启更新"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.restart_update_now(window, cx);
                        })),
                );
            }
            UpdateState::Ready { version, .. } => {
                info = info
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(status_dot(ok))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text)
                                    .child(crate::i18n::tf(
                                        "v{version} 已下载完成，可打开安装包完成安装",
                                        &[("version", version.clone())],
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(crate::i18n::t("便携版请打开安装包完成安装")),
                    );
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, self.hover_value("set:upd:act"), true)
                        .child(crate::i18n::t("打开安装包"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_ready_installer(cx);
                        })),
                );
            }
            UpdateState::InstallFailed { .. } | UpdateState::Failed(_) => {
                let reason = failure
                    .as_ref()
                    .map(|view| view.reason.clone())
                    .unwrap_or_default();
                info = info
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(status_dot(red))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text)
                                    .child(reason),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(red)
                            .child(crate::i18n::t("可重试，或前往官网手动下载安装包")),
                    );
                if let Some(view) = &failure {
                    raw_detail = Some(view.raw.clone());
                    if view.can_open_installer {
                        let path = view.installer_path.clone();
                        ctl = ctl.child(
                            button_shell(&s, "set:upd:open", SettingsButtonKind::Secondary, self.hover_value("set:upd:open"), true)
                                .child(crate::i18n::t("打开安装包"))
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("set:upd:open", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(path) = path.as_deref()
                                        && !update::open_installer(path)
                                    {
                                        this.show_notice(
                                            crate::i18n::t(
                                                "无法打开更新包，请打开安装包位置手动完成更新",
                                            )
                                            .to_string(),
                                        );
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    ctl = ctl.child(
                        ghost_button(&s, "set:upd:site", crate::i18n::t("前往官网"), self.hover_value("set:upd:site"))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:upd:site", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                                update::open_website();
                                cx.notify();
                            })),
                    );
                    ctl = ctl.child(
                        button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, self.hover_value("set:upd:act"), true)
                            .child(crate::i18n::t("重试"))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.retry_update_failure(cx);
                            })),
                    );
                }
            }
        }

        let mut update_block =
            v_flex().child(setting_row_custom(&s, info, ctl));
        if let Some(raw) = raw_detail {
            update_block = update_block.child(
                self.about_failure_detail(&s, raw, detail_open, cx),
            );
        }
        let update_section = section(crate::i18n::t("软件更新"), &s, vec![update_block]);

        // ---- 2. 相关链接：官网 / 项目主页（无边框灰面块 + 内缩细线分隔） ----
        let site_hover = self.hover_value("set:about:site");
        let repo_hover = self.hover_value("set:about:repo");
        let site_link = update::ABOUT_LINKS[0];
        let repo_link = update::ABOUT_LINKS[1];
        let site_row = setting_row_custom(
            &s,
            row_info(
                &s,
                crate::i18n::t(site_link.title),
                Some(site_link.host.to_string()),
            ),
            button_shell(&s, "set:about:site", SettingsButtonKind::Secondary, site_hover, true)
                .child(crate::i18n::t("打开"))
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
            &s,
            row_info(
                &s,
                crate::i18n::t(repo_link.title),
                Some(repo_link.host.to_string()),
            ),
            button_shell(&s, "set:about:repo", SettingsButtonKind::Secondary, repo_hover, true)
                .child(crate::i18n::t("打开"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:about:repo", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                    update::open_project();
                    cx.notify();
                })),
        );
        let links_section = section(
            crate::i18n::t("相关链接"),
            &s,
            vec![site_row, repo_row],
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
        let history_section = section(crate::i18n::t("版本历史"), &s, history_items);

        v_flex()
            .gap(px(SECTION_GAP))
            .child(brand_header(&s, &version, p.is_dark))
            .child(update_section)
            .child(links_section)
            .child(history_section)
    }
}
