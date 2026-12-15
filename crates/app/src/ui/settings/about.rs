//! 设置 → 关于与更新：当前版本、手动更新与版本历史。

use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn render_settings_about(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        // 展示串：开发版带 `-dev+g<短 sha>[.dirty]`；与内置亮点匹配仍用包版本。
        let version = crate::version::display();
        let pkg_version = env!("CARGO_PKG_VERSION");
        let dev = crate::edition::current().is_dev();
        let state = self.updates.status.clone();
        let act_hover = self.hover_value("set:upd:act");
        let open_hover = self.hover_value("set:upd:open");
        let site_hover = self.hover_value("set:upd:site");
        let detail_hover = self.hover_value("set:upd:detail");
        let copy_hover = self.hover_value("set:upd:copy");
        let detail_open = self.updates.failure_detail_open;
        let failure = update::failure_view(&state, update::installer_file_exists(&state));
        let ok = ok_text(&s);
        let red = p.danger;

        // 2 层信息：标题 + 一行简明人话状态 / 失败原因（窄窗自然折行不裁切）。
        let (status_line, status_color): (String, Hsla) = match &state {
            UpdateState::Idle if dev => (
                crate::i18n::t("开发版不参与更新").to_string(),
                s.text3,
            ),
            UpdateState::Idle => (crate::i18n::t("尚未检查").to_string(), s.text3),
            UpdateState::Checking => (crate::i18n::t("正在检查…").to_string(), s.text2),
            UpdateState::Current => (crate::i18n::t("已是最新").to_string(), ok),
            UpdateState::Available(offer) => (
                crate::i18n::tf(
                    "发现新版本 v{version}（{size}）",
                    &[
                        ("version", offer.version.clone()),
                        ("size", offer.asset_size_label()),
                    ],
                ),
                s.text_strong,
            ),
            UpdateState::Downloading {
                offer,
                received,
                total,
            } => {
                let line = match update::progress_percent(*received, *total) {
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
                (line, s.text2)
            }
            UpdateState::Verifying { offer } => (
                crate::i18n::tf(
                    "正在校验 v{version} 的安装包…",
                    &[("version", offer.version.clone())],
                ),
                s.text2,
            ),
            UpdateState::Installing { version, .. } => (
                crate::i18n::tf("正在安装 v{version}…", &[("version", version.clone())]),
                s.text2,
            ),
            UpdateState::Restarting { version } => (
                crate::i18n::tf(
                    "v{version} 安装完成，正在重启…",
                    &[("version", version.clone())],
                ),
                ok,
            ),
            UpdateState::Staged { version, .. } => (
                crate::i18n::tf(
                    "v{version} 已下载完成，等待安装并重启",
                    &[("version", version.clone())],
                ),
                ok,
            ),
            UpdateState::Ready { version, .. } => (
                crate::i18n::tf(
                    "v{version} 已下载完成，可打开安装包完成安装",
                    &[("version", version.clone())],
                ),
                ok,
            ),
            UpdateState::InstallFailed { .. } | UpdateState::Failed(_) => (
                failure
                    .as_ref()
                    .map(|view| view.reason.clone())
                    .unwrap_or_default(),
                red,
            ),
        };

        let mut info = v_flex()
            .flex_1()
            .min_w(px(200.))
            .gap(px(3.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(format!("Fullfold v{version}")),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(status_color)
                    .child(status_line),
            );
        if detail_open {
            if let Some(view) = &failure {
                info = info.child(
                    div()
                        .mt(px(4.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(s.control_bg)
                        .border_1()
                        .border_color(s.border_soft)
                        .text_size(px(11.))
                        .line_height(relative(1.45))
                        .text_color(s.text2)
                        .child(view.raw.clone()),
                );
            }
        }

        let mut ctl = h_flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .flex_shrink_0();
        match &state {
            UpdateState::Checking => {
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, 0., false)
                        .child(crate::i18n::t("检查中…").to_string()),
                );
            }
            UpdateState::Idle | UpdateState::Current => {
                ctl = ctl.child(
                    button_shell(
                        &s,
                        "set:upd:act",
                        SettingsButtonKind::Primary,
                        act_hover,
                        true,
                    )
                    .child(crate::i18n::t("检查更新").to_string())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.check_updates(true, false, cx);
                    })),
                );
            }
            UpdateState::Available(_) => {
                ctl = ctl.child(
                    button_shell(
                        &s,
                        "set:upd:act",
                        SettingsButtonKind::Primary,
                        act_hover,
                        true,
                    )
                    .child(crate::i18n::t("立即更新").to_string())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.download_update(cx);
                    })),
                );
            }
            UpdateState::Downloading { .. } | UpdateState::Verifying { .. } => {
                ctl = ctl.child(
                    button_shell(
                        &s,
                        "set:upd:act",
                        SettingsButtonKind::Secondary,
                        act_hover,
                        true,
                    )
                    .child(crate::i18n::t("取消下载").to_string())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_update_download(cx);
                    })),
                );
            }
            UpdateState::Staged { .. } => {
                // 安装入口只打开确认轻卡；真正安装必须由用户在轻卡上确认。
                ctl = ctl.child(
                    button_shell(
                        &s,
                        "set:upd:act",
                        SettingsButtonKind::Primary,
                        act_hover,
                        true,
                    )
                    .child(crate::i18n::t("安装并重启").to_string())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.updates.open_install_prompt();
                        cx.notify();
                    })),
                );
            }
            UpdateState::Ready { path, .. } => {
                let path = path.clone();
                ctl = ctl.child(
                    button_shell(
                        &s,
                        "set:upd:act",
                        SettingsButtonKind::Primary,
                        act_hover,
                        true,
                    )
                    .child(crate::i18n::t("打开安装包").to_string())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !update::open_installer(&path) {
                            this.show_notice(
                                crate::i18n::t("无法打开更新包，请打开安装包位置手动完成更新")
                                    .to_string(),
                            );
                        }
                        cx.notify();
                    })),
                );
            }
            UpdateState::Installing { .. } | UpdateState::Restarting { .. } => {
                ctl = ctl.child(
                    button_shell(&s, "set:upd:act", SettingsButtonKind::Primary, 0., false)
                        .child(crate::i18n::t("处理中…").to_string()),
                );
            }
            UpdateState::Failed(_) | UpdateState::InstallFailed { .. } => {
                if let Some(view) = &failure {
                    ctl = ctl.child(
                        button_shell(
                            &s,
                            "set:upd:act",
                            SettingsButtonKind::Primary,
                            act_hover,
                            true,
                        )
                        .child(crate::i18n::t("重试").to_string())
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:act", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.retry_update_failure(cx);
                        })),
                    );
                    if view.can_open_installer {
                        if let Some(path) = view.installer_path.clone() {
                            ctl = ctl.child(
                                button_shell(
                                    &s,
                                    "set:upd:open",
                                    SettingsButtonKind::Secondary,
                                    open_hover,
                                    true,
                                )
                                .child(crate::i18n::t("打开安装包").to_string())
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:upd:open",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if !update::open_installer(&path) {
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
                    }
                    ctl = ctl.child(
                        ghost_button(&s, "set:upd:site", crate::i18n::t("前往官网"), site_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:upd:site", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                                update::open_website();
                                cx.notify();
                            })),
                    );
                    let detail_label = if detail_open {
                        crate::i18n::t("收起详情")
                    } else {
                        crate::i18n::t("查看详情")
                    };
                    ctl = ctl.child(
                        ghost_button(&s, "set:upd:detail", detail_label, detail_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:upd:detail",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.updates.toggle_failure_detail();
                                cx.notify();
                            })),
                    );
                    if detail_open {
                        let raw = view.raw.clone();
                        ctl = ctl.child(
                            ghost_button(
                                &s,
                                "set:upd:copy",
                                crate::i18n::t("复制错误详情"),
                                copy_hover,
                            )
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:upd:copy",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(raw.clone()));
                                this.show_notice(
                                    crate::i18n::t("已复制错误详情").to_string(),
                                );
                                cx.notify();
                            })),
                        );
                    }
                }
            }
        }

        let version_row = h_flex()
            .relative()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .min_h(px(ROW_MIN_H))
            .px(px(12.))
            .py(px(8.))
            .child(info)
            .child(ctl);
        let version_section = section(crate::i18n::t("软件版本"), &s, vec![version_row]);

        // ---- 2. 版本历史（Quiet 式可展开列表，首条默认展开） ----
        let mut history_items: Vec<Div> = Vec::new();
        for release in crate::whats_new::RELEASES.iter() {
            let expanded = self.updates.version_history_open == Some(release.version);
            let is_current = release.version == pkg_version;
            let header = h_flex()
                .id(format!("set:ver:toggle:{}", release.version))
                .items_center()
                .justify_between()
                .gap(px(8.))
                .py(px(8.))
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
                                    .bg(s.hover)
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text2)
                                    .child(crate::i18n::t("当前版本")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.5))
                        .text_color(s.text3)
                        .child(if expanded { crate::i18n::t("收起 ▴") } else { crate::i18n::t("展开 ▾") }),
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
                .px(px(12.));
            item = item.child(header);
            if expanded {
                item = item.child(
                    v_flex()
                        .pb(px(10.))
                        .gap(px(6.))
                        .children(release.highlights.iter().map(|highlight| {
                            v_flex()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.text2)
                                        .child(crate::i18n::t(highlight.title)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(relative(1.5))
                                        .text_color(s.text3)
                                        .child(crate::i18n::t(highlight.detail)),
                                )
                        })),
                );
            }
            history_items.push(div().child(item));
        }
        let history_section = section(crate::i18n::t("版本历史"), &s, history_items);

        v_flex()
            .gap(px(SECTION_GAP))
            .child(version_section)
            .child(history_section)
    }
}
