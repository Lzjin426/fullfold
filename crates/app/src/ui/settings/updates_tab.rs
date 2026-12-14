//! Settings update.

use super::*;

impl AppView {
    pub(super) fn render_update_card(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        // 展示串：开发版带 `-dev+g<短 sha>[.dirty]`；与内置亮点匹配仍用包版本。
        let version = crate::version::display();
        let pkg_version = env!("CARGO_PKG_VERSION");
        let auto = self.settings.auto_check_updates;
        // 开发版不参与应用内更新：正式版安装包会覆盖本机开发版。
        let dev = crate::edition::current().is_dev();
        let state = self.updates.status.clone();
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
                format!("正在核对 v{} 的更新包完整性…", offer.version),
                p.text_secondary,
            ),
            UpdateState::Installing { version, .. } => (
                format!("正在安装 v{version}（无需操作）…"),
                p.text_secondary,
            ),
            UpdateState::Restarting { version } => {
                (format!("v{version} 安装完成，正在重启…"), green)
            }
            UpdateState::Staged { version, .. } => (
                format!(
                    "v{version} 已就绪 · 重启即可更新（你的本地储存库数据完全不受影响）"
                ),
                green,
            ),
            UpdateState::InstallFailed {
                version, message, ..
            } => (
                format!("v{version} 自动安装未完成：{message}"),
                red,
            ),
            UpdateState::Ready { version, .. } => (
                format!("v{version} 已下载并通过校验 · 请打开安装包完成安装"),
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
        let staged = matches!(state, UpdateState::Staged { .. });
        let downloading = matches!(state, UpdateState::Downloading { .. });
        // Ready = 当前运行方式不支持自动安装；InstallFailed = 自动安装失败。
        // 两者都保留「打开安装包位置」兜底，其余状态不把文件夹当默认路径。
        let revealable = matches!(
            state,
            UpdateState::Ready { .. } | UpdateState::InstallFailed { .. }
        );

        let small_button = |id: &str, label: &str, hover: f32, primary: bool, enabled: bool| {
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
            let expanded = self.updates.version_history_open == Some(release.version);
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
                                this.updates.version_history_open =
                                    if this.updates.version_history_open == Some(release.version) {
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
                                            "当前版本 v{version} · 更新源 GitHub Releases · 新版本就绪后由你决定何时重启，绝不打断手头的事"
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
                    .gap(px(12.))
                    .when(!dev, |d| d.cursor_pointer())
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
                                    .child("启动时自动检查更新"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(relative(1.5))
                                    .text_color(p.text_tertiary)
                                    .child(if dev {
                                        "开发版固定关闭自动更新；正式版安装包不会被下载或覆盖本机".to_string()
                                    } else {
                                        "每次启动自动检查，10 分钟内不重复请求；离线或网络异常时静默跳过，不打扰阅读".to_string()
                                    }),
                            ),
                    )
                    .child(toggle_switch(&p, auto && !dev).flex_shrink_0())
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
                            .when(downloading, |d| {
                                d.child(
                                    small_button(
                                        "set:upd:cancel",
                                        "取消下载",
                                        dl_hover,
                                        false,
                                        true,
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:upd:cancel",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.cancel_update_download(cx);
                                    })),
                                )
                            })
                            .when(staged, |d| {
                                d.child(
                                    small_button(
                                        "set:upd:defer",
                                        "下次退出时更新",
                                        retry_hover,
                                        false,
                                        true,
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:upd:defer",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.defer_update_to_quit(cx);
                                    })),
                                )
                                .child(
                                    small_button(
                                        "set:upd:restart",
                                        "立即重启更新",
                                        retry_hover,
                                        true,
                                        true,
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:upd:restart",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.restart_update_now(cx);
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
                                        let path = match &this.updates.status {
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
}
