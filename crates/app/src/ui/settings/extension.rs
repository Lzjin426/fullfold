//! Settings extension.

use super::rows::*;
use super::*;

impl AppView {
    /// 浏览器插件管理子视图：配对码 / 浏览器记录 / 升级指引 / 安装教程全部保留。
    pub(super) fn render_settings_extension(&mut self, cx: &mut Context<Self>) -> Div {
        if !self.window_controls.settings_ext_manage {
            return self.render_extension_overview(cx);
        }
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let connected = self.pair_connected;
        let bridge_addr = self.bridge.as_ref().map(|h| h.addr().to_string());
        let bridge_error = self.bridge_error.clone();
        // 优先用桥的实时记录（本会话刚连接过），桥未启动时回退到启动时读到的持久化记录。
        let mut reports: Vec<fullfold_bridge::ExtensionBrowserReport> = match &self.bridge {
            Some(handle) => handle.extension_info().browsers.into_values().collect(),
            None => self.extension_reports.clone(),
        };
        reports.sort_by(|a, b| b.seen_at.cmp(&a.seen_at));
        // 连接状态以桥里仍有效的 token 归属为准，断开后不会继续显示旧的「已连接」。
        let connected_browsers: std::collections::BTreeSet<String> = match &self.bridge {
            Some(handle) => handle.connected_browsers().into_iter().collect(),
            None => std::collections::BTreeSet::new(),
        };
        let bundled_extension_version = crate::extension_version::bundled_version();
        let min_compatible = Some(crate::extension_version::MIN_COMPATIBLE_VERSION);
        // 只有低于最低兼容版本才算真正不兼容；普通小版本差异交给商店静默更新。
        let incompatible_browsers = crate::extension_version::incompatible_browsers(
            &reports,
            min_compatible,
        );
        let incompatible_summary =
            crate::extension_version::incompatible_summary(&incompatible_browsers);

        let now = web_time::SystemTime::now();
        let check_hover = self.hover_value("set:ext:check");
        let status_color = if connected {
            ok_text(&s)
        } else {
            s.text3
        };
        let check_fg = crate::palette::mix(s.text2, s.text_strong, check_hover);
        let check_button = button_shell(
            &s,
            "set:ext:check",
            SettingsButtonKind::Secondary,
            check_hover,
            true,
        )
        .child(icon_el(IconName::RefreshCw, 11.5, check_fg))
        .child(crate::i18n::t("检测"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:ext:check", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.pair_conn_at = None;
            this.pair_connected = this.pair_connected_now();
            if this.pair_connected {
                this.show_notice(crate::i18n::t("插件连接正常").into());
            } else {
                this.show_notice(crate::i18n::t("还没有收到插件连接：确认浏览器已安装插件并完成配对").into());
            }
            cx.notify();
        }));

        // ---- 1. 连接状态 ----
        let status_title = match bundled_extension_version {
            Some(v) => crate::i18n::tf("浏览器插件 v{v}", &[("v", format!("{}", v))]),
            None => crate::i18n::t("浏览器插件").to_string(),
        };
        let service_desc = if bridge_addr.is_some() {
            crate::i18n::t("连接服务正常（仅本机通信）")
        } else {
            crate::i18n::t("插件连接服务未启动")
        };
        let status_ctl = h_flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(status_color)
                    .child(if connected { crate::i18n::t("已连接") } else { crate::i18n::t("待配对") }),
            )
            .child(check_button);

        let has_browser_note = reports.is_empty() && connected;
        let mut status_rows: Vec<Div> = Vec::new();
        status_rows.push(setting_row_custom(
            &s,
            app_row_info_icon(&s, IconName::Globe, status_title, [service_desc.to_string()]),
            status_ctl,
        ));

        // 已连接的浏览器/扩展会话列表：逐条显示浏览器名称、连接状态与版本，
        // 已连接项可单独「断开连接」（二次确认后只吊销对应 token）。
        status_rows.extend(self.render_extension_browser_rows(
            cx,
            &s,
            &reports,
            &connected_browsers,
            now,
            min_compatible,
        ));

        if !reports.is_empty() || !connected_browsers.is_empty() || connected {
            status_rows.push(
                v_flex().px(px(12.)).py(px(8.)).child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.5))
                        .text_color(s.text3)
                        .child(crate::i18n::t(
                            "「断开连接」只撤销该浏览器的配对授权，不影响历史剪藏、其他已连接浏览器或升级提示；「移除记录」只删除历史记录；「清除全部」会撤销当前库的所有配对授权并清空浏览器记录。",
                        )),
                ),
            );
        }
        if has_browser_note && connected_browsers.is_empty() {
            status_rows.push(
                v_flex()
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(s.text2)
                            .child(crate::i18n::t("还没有收到插件版本（旧插件可能不带版本信息）")),
                    ),
            );
        }
        if let Some(err) = bridge_error {
            status_rows.push(
                v_flex()
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.danger)
                            .child(err),
                    ),
            );
        }

        if let Some(min) = min_compatible
            && !incompatible_browsers.is_empty()
        {
            let title = match incompatible_browsers.as_slice() {
                [browser] => {
                    let label = crate::extension_version::browser_label(&browser.browser);
                    match &browser.version {
                        Some(version) => crate::i18n::tf(
                            "{label} 的插件版本过低（v{version}，最低兼容 v{min}）",
                            &[
                                ("label", label),
                                ("version", version.clone()),
                                ("min", min.to_string()),
                            ],
                        ),
                        None => crate::i18n::tf(
                            "{label} 里的插件过旧（最低兼容 v{min}）",
                            &[("label", label), ("min", min.to_string())],
                        ),
                    }
                }
                browsers => crate::i18n::tf(
                    "有 {} 个浏览器的插件版本过低（最低兼容 v{min}）",
                    &[
                        ("0", format!("{}", browsers.len())),
                        ("min", min.to_string()),
                    ],
                ),
            };
            let chrome_store = self.extension_link_button(
                &s,
                "set:ext:update-chrome",
                crate::i18n::t("Chrome 应用商店"),
                crate::extension_version::CHROME_WEB_STORE_URL,
                IconName::ExternalLink,
                SettingsButtonKind::Secondary,
                cx,
            );
            let edge_store = self.extension_link_button(
                &s,
                "set:ext:update-edge",
                crate::i18n::t("Edge 应用商店"),
                crate::extension_version::EDGE_ADDONS_URL,
                IconName::ExternalLink,
                SettingsButtonKind::Secondary,
                cx,
            );
            let offline_zip = self.extension_link_button(
                &s,
                "set:ext:update-zip",
                crate::i18n::t("下载最新离线压缩包"),
                crate::extension_version::OFFLINE_EXTENSION_ZIP_URL,
                IconName::Download,
                SettingsButtonKind::Ghost,
                cx,
            );
            status_rows.push(div().child(
                v_flex()
                    .px(px(12.))
                    .py(px(8.))
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon_el(IconName::Info, 14., s.text2))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text)
                                    .child(title),
                            ),
                    )
                    .when(incompatible_browsers.len() > 1, |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(incompatible_summary),
                        )
                    })
                    .child(
                        v_flex()
                            .gap(px(3.))
                            .text_size(px(11.5))
                            .line_height(relative(1.45))
                            .text_color(s.text2)
                            .child(crate::i18n::t(
                                "1. 从 Chrome 应用商店或 Edge 应用商店更新 Fullfold",
                            ))
                            .child(crate::i18n::t(
                                "2. 更新后回到浏览器扩展管理页，确认只保留一个 Fullfold 插件",
                            ))
                            .child(crate::i18n::t(
                                "3. 若无法访问商店，点下方「下载最新离线压缩包」手动重新加载",
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(chrome_store)
                            .child(edge_store)
                            .child(offline_zip),
                    ),
            ));
        }

        let status_section = section(crate::i18n::t("连接状态"), &s, status_rows);

        // ---- 2. 配对码（柔和无描边浅底块） ----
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
            crate::i18n::t("配对码已使用，重新生成可配对其他浏览器").to_string()
        } else if expires_left == 0 {
            crate::i18n::t("配对码已过期，请重新生成").to_string()
        } else {
            crate::i18n::tf("有效期剩余 {0}:{1}", &[("0", format!("{}", expires_left / 60)), ("1", format!("{:02}", expires_left % 60))])
        };
        let copy_hover = self.hover_value("set:pair:copy");
        let regen_hover = self.hover_value("set:pair:regen");
        let code_for_copy = code.clone();
        let copy_button = {
            let fg = crate::palette::mix(s.text2, s.text_strong, copy_hover);
            button_shell(&s, "set:pair:copy", SettingsButtonKind::Secondary, copy_hover, true)
                .child(icon_el(IconName::Copy, 12.5, fg))
                .child(crate::i18n::t("复制"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:pair:copy", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(c) = &code_for_copy {
                        cx.write_to_clipboard(ClipboardItem::new_string(c.clone()));
                        this.show_notice(crate::i18n::t("已复制 6 位配对码").into());
                        cx.notify();
                    }
                }))
        };
        let regen_button = {
            let fg = crate::palette::mix(s.text2, s.text_strong, regen_hover);
            button_shell(&s, "set:pair:regen", SettingsButtonKind::Ghost, regen_hover, true)
                .child(icon_el(IconName::RotateCcw, 12.5, fg))
                .child(crate::i18n::t("重新生成"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:pair:regen", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(handle) = &this.bridge {
                        handle.refresh_pair_code();
                        this.pair_conn_at = None;
                        this.show_notice(crate::i18n::t("已刷新配对码").into());
                        cx.notify();
                    }
                }))
        };
        let pair_surface = v_flex()
            .px(px(12.))
            .py(px(10.))
            .gap(px(6.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(code_display),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.))
                            .child(copy_button)
                            .child(regen_button),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(s.text3)
                    .child(countdown),
            );
        let pair_section = section(crate::i18n::t("配对码"), &s, vec![pair_surface]);

        // ---- 3. 安装与管理 ----
        let clear_hover = self.hover_value("set:ext:clear");
        let clear_button = {
            button_shell(&s, "set:ext:clear", SettingsButtonKind::Ghost, clear_hover, true)
                .text_color(p.danger)
                .child(icon_el(IconName::Trash, 11.5, p.danger))
                .child(crate::i18n::t("清除全部"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:ext:clear", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.clear_all_extension_connections();
                    cx.notify();
                }))
        };
        let mut install_rows = self.render_extension_install_rows(&s, cx);
        install_rows.push(setting_row(
            &s,
            crate::i18n::t("已配对浏览器"),
            Some(if connected_browsers.is_empty() {
                if reports.is_empty() {
                    crate::i18n::t("暂无浏览器上报版本").to_string()
                } else {
                    crate::i18n::tf(
                        "{} 个浏览器上报过版本，当前没有已连接会话",
                        &[("0", format!("{}", reports.len()))],
                    )
                }
            } else {
                crate::i18n::tf(
                    "{} 个浏览器已连接",
                    &[("0", format!("{}", connected_browsers.len()))],
                )
            }),
            if !reports.is_empty() || !connected_browsers.is_empty() || connected {
                clear_button.into_any_element()
            } else {
                div().into_any_element()
            },
        ));
        let install_section = section(crate::i18n::t("安装与管理"), &s, install_rows);

        let back_hover = self.hover_value("set:ext:back");
        let back_btn = ghost_button(
            &s,
            "set:ext:back",
            crate::i18n::t("返回"),
            back_hover,
        )
        .child(icon_el(IconName::ArrowLeft, 11.5, s.text2))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:ext:back", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.window_controls.settings_ext_manage = false;
            this.window_controls.settings_ext_manual_open = false;
            this.window_controls.settings_ext_disconnect = None;
            cx.notify();
        }));
        let back_row = h_flex().items_center().gap(px(10.)).child(back_btn).child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text_strong)
                .child(crate::i18n::t("插件连接管理")),
        );
        v_flex()
            .gap(px(SECTION_GAP))
            .child(back_row)
            .child(status_section)
            .child(pair_section)
            .child(install_section)
    }

    /// 清除全部：有桥时事务式撤销授权并清空记录；无桥/无库时仍清空持久版本历史、
    /// 缓存、升级提醒与提示签名。任何结果都按实际授权与记录同步 App 状态与文案，
    /// 清除+回滚双失败时如实展示部分结果，无桥刷新也不误报授权状态。
    fn clear_all_extension_connections(&mut self) {
        let before = self.extension_reports_snapshot();
        let bridge_result = self.bridge.as_ref().map(|handle| {
            let result = handle.revoke_all_tokens();
            let after: Vec<fullfold_bridge::ExtensionBrowserReport> =
                handle.extension_info().browsers.into_values().collect();
            let auth_remaining = handle.has_active_tokens();
            (result, after, auth_remaining)
        });
        if let Some((result, after, auth_remaining)) = bridge_result {
            match result {
                Ok(()) => {
                    self.apply_extension_clear_sync(&before, after, auth_remaining, true);
                    if auth_remaining {
                        let reason = crate::i18n::t("当前库仍有配对授权");
                        self.show_notice(
                            crate::extension_version::clear_partial_records_copy(reason).into(),
                        );
                    } else {
                        self.show_notice(
                            crate::i18n::t(
                                "已清除全部浏览器记录和授权，当前库的所有配对已断开，请重新配对",
                            )
                            .into(),
                        );
                    }
                }
                Err(error) => {
                    let reports_remaining = !after.is_empty();
                    // 失败时桥可能尚未作废待确认请求，保留仍有效的确认条。
                    self.apply_extension_clear_sync(&before, after, auth_remaining, false);
                    self.show_notice(
                        crate::extension_version::clear_failure_copy(
                            &error,
                            auth_remaining,
                            reports_remaining,
                        )
                        .into(),
                    );
                }
            }
            return;
        }
        match crate::extension_version::clear_report_records() {
            Ok(()) => {
                let auth_remaining = self.current_library_has_tokens();
                self.apply_extension_clear_sync(&before, Vec::new(), auth_remaining, true);
                if auth_remaining {
                    let reason = crate::i18n::t("连接服务未启动");
                    self.show_notice(
                        crate::extension_version::clear_partial_records_copy(reason).into(),
                    );
                } else {
                    self.show_notice(crate::extension_version::clear_no_auth_copy().into());
                }
            }
            Err(error) => {
                let auth_remaining = self.current_library_has_tokens();
                let reports_remaining = !before.is_empty();
                self.apply_extension_clear_sync(
                    &before,
                    before.clone(),
                    auth_remaining,
                    false,
                );
                self.show_notice(
                    crate::extension_version::clear_failure_copy(
                        &error,
                        auth_remaining,
                        reports_remaining,
                    )
                    .into(),
                );
            }
        }
    }

    /// 按实际授权与记录同步缓存、连接徽标、升级通知卡与提示签名；需要时收起确认条。
    fn apply_extension_clear_sync(
        &mut self,
        before: &[fullfold_bridge::ExtensionBrowserReport],
        after: Vec<fullfold_bridge::ExtensionBrowserReport>,
        auth_remaining: bool,
        clear_pair_prompt: bool,
    ) {
        let min_compatible = Some(crate::extension_version::MIN_COMPATIBLE_VERSION);
        let sync = crate::extension_version::sync_after_clear(
            before,
            &after,
            auth_remaining,
            min_compatible,
            self.settings.extension_prompted.as_deref(),
        );
        self.extension_reports = after;
        self.pair_connected =
            crate::extension_version::connection_ready(self.bridge.is_some(), sync.auth_remaining);
        self.pair_conn_at = None;
        if sync.remove_update_card {
            self.notices.remove_card("extension-update");
        }
        if self.settings.extension_prompted != sync.prompted {
            self.settings.extension_prompted = sync.prompted;
            crate::settings::save(&self.settings);
        }
        if clear_pair_prompt {
            self.pair_prompt = None;
        }
    }
}
