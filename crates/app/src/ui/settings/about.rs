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
        let check_hover = self.hover_value("set:upd:check");
        let dl_hover = self.hover_value("set:upd:download");
        let retry_hover = self.hover_value("set:upd:retry");
        let reveal_hover = self.hover_value("set:upd:reveal");
        let busy = state.is_busy();
        let install_failed = matches!(state, UpdateState::InstallFailed { .. });

        let green = ok_text(&s);
        let red = p.danger;
        let (status_short, status_color, detail) = match &state {
            UpdateState::Idle if dev => (
                crate::i18n::t("开发版不参与更新").to_string(),
                s.text3,
                None,
            ),
            UpdateState::Idle => (crate::i18n::t("尚未检查").to_string(), s.text3, None),
            UpdateState::Checking => (
                crate::i18n::t("正在检查…").to_string(),
                s.text2,
                None,
            ),
            UpdateState::Current => (crate::i18n::t("已是最新").to_string(), green, None),
            UpdateState::Available(offer) => (
                crate::i18n::t("发现新版本").to_string(),
                s.text_strong,
                Some(crate::i18n::tf("v{} · {} · 发布说明见 GitHub", &[("0", format!("{}", offer.version)), ("1", format!("{}", offer.asset_size_label()))])),
            ),
            UpdateState::Downloading {
                offer,
                received,
                total,
            } => {
                let suffix = match update::progress_percent(*received, *total) {
                    Some(percent) => format!(" {percent}%"),
                    None => String::new(),
                };
                (
                    crate::i18n::tf("下载中{suffix}", &[("suffix", format!("{}", suffix))]),
                    s.text2,
                    Some(crate::i18n::tf("正在下载 v{}（{}）…", &[("0", format!("{}", offer.version)), ("1", format!("{}", offer.asset_size_label()))])),
                )
            }
            UpdateState::Verifying { offer } => (
                crate::i18n::t("校验中…").to_string(),
                s.text2,
                Some(crate::i18n::tf("正在核对 v{} 的更新包完整性…", &[("0", format!("{}", offer.version))])),
            ),
            UpdateState::Installing { version, .. } => (
                crate::i18n::t("正在安装…").to_string(),
                s.text2,
                Some(crate::i18n::tf("正在安装 v{version}（无需操作）…", &[("version", format!("{}", version))])),
            ),
            UpdateState::Restarting { version } => (
                crate::i18n::t("正在重启…").to_string(),
                green,
                Some(crate::i18n::tf("v{version} 安装完成，正在重启…", &[("version", format!("{}", version))])),
            ),
            UpdateState::Staged { version, .. } => (
                crate::i18n::t("待重启更新").to_string(),
                green,
                Some(crate::i18n::tf("v{version} 已就绪 · 重启即可更新（你的本地储存库数据完全不受影响）", &[("version", format!("{}", version))])),
            ),
            UpdateState::InstallFailed {
                version, message, ..
            } => (
                crate::i18n::t("安装未完成").to_string(),
                red,
                Some(crate::i18n::tf("v{version} 安装未完成：{message}", &[("version", format!("{}", version)), ("message", format!("{}", message))])),
            ),
            UpdateState::Ready { version, .. } => (
                crate::i18n::t("已下载").to_string(),
                green,
                Some(crate::i18n::tf("v{version} 已下载并通过校验 · 请打开安装包完成安装", &[("version", format!("{}", version))])),
            ),
            UpdateState::Failed(err) => (crate::i18n::t("检查失败").to_string(), red, Some(err.clone())),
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

        let action_button = |id: &str, label: &str, hover: f32, primary: bool, enabled: bool| {
            let kind = if primary {
                SettingsButtonKind::Primary
            } else {
                SettingsButtonKind::Secondary
            };
            // 禁用态由 button_shell 统一降为弱文字并关闭悬停与指针。
            button_shell(&s, id, kind, hover, enabled).child(label.to_string())
        };

        // ---- 1. 软件版本与手动更新 ----
        let mut info = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(format!("Fullfold v{version}")),
            )
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(s.text3)
                    .child(crate::i18n::t("发现新版本时仅在软件内温和提醒，由你点击才更新")),
            );
        if let Some(detail) = detail {
            info = info.child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(status_color)
                    .child(detail),
            );
        }
        if let Some(path) = installer {
            info = info.child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(11.))
                    .text_color(s.text3)
                    .child(path),
            );
        }

        let mut ctl = h_flex().items_center().gap(px(8.)).child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(status_color)
                .child(status_short),
        );
        if !revealable {
            let label = if matches!(state, UpdateState::Checking) {
                crate::i18n::t("检查中…")
            } else if busy {
                crate::i18n::t("处理中…")
            } else {
                crate::i18n::t("检查更新")
            };
            let mut btn = action_button("set:upd:check", label, check_hover, true, !busy);
            if !busy {
                btn = btn
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:check", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.check_updates(true, false, cx);
                    }));
            }
            ctl = ctl.child(btn);
        }
        if available {
            ctl = ctl.child(
                action_button("set:upd:download", crate::i18n::t("下载更新"), dl_hover, true, true)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:download", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.download_update(cx);
                    })),
            );
        }
        if downloading {
            ctl = ctl.child(
                action_button("set:upd:cancel", crate::i18n::t("取消下载"), dl_hover, false, true)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:cancel", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_update_download(cx);
                    })),
            );
        }
        if staged {
            ctl = ctl
                .child(
                    action_button("set:upd:defer", crate::i18n::t("下次退出时更新"), retry_hover, false, true)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:defer", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.defer_update_to_quit(cx);
                        })),
                )
                .child(
                    action_button("set:upd:restart", crate::i18n::t("立即重启更新"), retry_hover, true, true)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("set:upd:restart", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.restart_update_now(cx);
                        })),
                );
        }
        if install_failed {
            ctl = ctl.child(
                action_button("set:upd:retry", crate::i18n::t("重试安装"), retry_hover, true, true)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:retry", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.retry_update_install(cx);
                    })),
            );
        }
        if revealable {
            ctl = ctl.child(
                action_button("set:upd:reveal", crate::i18n::t("打开安装包位置"), reveal_hover, false, true)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:upd:reveal", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let path = match &this.updates.status {
                            UpdateState::Ready { path, .. }
                            | UpdateState::InstallFailed { path, .. } => Some(path.clone()),
                            _ => None,
                        };
                        if let Some(path) = path {
                            update::reveal_installer(&path);
                        }
                        cx.notify();
                    })),
            );
        }

        let version_row = setting_row_custom(&s, info, ctl);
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
