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
        let s = SettingsStyle::for_palette(p.is_dark);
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

        // 各浏览器上报的版本（旧版标出，保留最近连接时间）。
        for report in reports.iter() {
            let label = crate::extension_version::browser_label(&report.browser);
            let older = crate::extension_version::should_prompt_update(
                report.version.as_deref(),
                bundled_extension_version,
            );
            let unknown = report.version.is_none() && bundled_extension_version.is_some();
            let stale = older || unknown;
            let version_text = match report.version.as_deref() {
                Some(version) => format!("v{version}"),
                None => crate::i18n::t("版本未知").to_string(),
            };
            let age = crate::extension_version::seen_age(now, report.seen_at);
            let dot = if stale { s.warn_text } else { s.ok_dot };
            let stale_text = warn_text(&s);
            let mut title_row = h_flex()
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
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(label.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(if stale { stale_text } else { s.text2 })
                        .child(version_text),
                );
            if stale {
                title_row = title_row.child(
                    div()
                        .px(px(7.))
                        .py(px(1.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(crate::palette::alpha_mul(s.warn_text, 0.14))
                        .text_size(px(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(stale_text)
                        .child(if older { crate::i18n::t("需更新") } else { crate::i18n::t("可能是旧版") }),
                );
            }
            let info = v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(title_row)
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(s.text3)
                        .child(crate::i18n::tf("最近连接 {age}", &[("age", format!("{}", age))])),
                );
            let remove_key = format!("set:ext:remove:{}", report.browser);
            let remove_hover = self.hover_value(&remove_key);
            let remove_fg = crate::palette::mix(s.text2, s.text_strong, remove_hover);
            let remove_browser = report.browser.clone();
            let remove_label = label.clone();
            let hover_key = remove_key.clone();
            let remove_button = button_shell(
                &s,
                &remove_key,
                SettingsButtonKind::Ghost,
                remove_hover,
                true,
            )
            .child(icon_el(IconName::Trash, 11.5, remove_fg))
            .child(crate::i18n::t("移除记录"))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.remove_extension_browser_record(&remove_browser, &remove_label);
                cx.notify();
            }));
            status_rows.push(setting_row_custom(&s, info, remove_button));
        }

        if !reports.is_empty() || connected {
            status_rows.push(
                v_flex().px(px(12.)).py(px(8.)).child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.5))
                        .text_color(s.text3)
                        .child(crate::i18n::t(
                            "「移除记录」只删除历史记录，不会撤销该浏览器的配对授权；「清除全部」会撤销当前库的所有配对授权，并清空全部浏览器插件记录和版本历史。",
                        )),
                ),
            );
        }
        if has_browser_note {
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

        if let Some(bundled) = bundled_extension_version
            && let Some(_) = outdated_browsers.first()
        {
            let title = match outdated_browsers.as_slice() {
                [browser] => {
                    let label = crate::extension_version::browser_label(&browser.browser);
                    match &browser.version {
                        Some(version) => {
                            crate::i18n::tf("{label} 插件有新版本（v{version} → v{bundled}）", &[("label", format!("{}", label)), ("version", format!("{}", version)), ("bundled", format!("{}", bundled))])
                        }
                        None => crate::i18n::tf("{label} 里的插件可能是旧版（最新 v{bundled}）", &[("label", format!("{}", label)), ("bundled", format!("{}", bundled))]),
                    }
                }
                browsers => crate::i18n::tf("有 {} 个浏览器的插件需要更新（最新 v{bundled}）", &[("0", format!("{}", browsers.len())), ("bundled", format!("{}", bundled))]),
            };
            let link_hover = self.hover_value("set:ext:update-link");
            let link_color = crate::palette::mix(s.text3, s.text_strong, link_hover);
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
                    .when(outdated_browsers.len() > 1, |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(outdated_summary),
                        )
                    })
                    .child(
                        v_flex()
                            .gap(px(3.))
                            .text_size(px(11.5))
                            .text_color(s.text2)
                            .child(crate::i18n::t("1. 去 GitHub Releases 下载 fullfold-extension-chromium-*.zip"))
                            .child(crate::i18n::t("2. 解压并覆盖原来加载的插件文件夹"))
                            .child(crate::i18n::t("3. 打开 chrome://extensions，点插件卡片上的刷新")),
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
                            .child(crate::i18n::t("打开 Releases 页面"))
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
        let ext_dir = find_extension_dist_dir();
        let ext_open_hover = self.hover_value("set:ext:open-dir");
        let ext_dir_for_click = ext_dir.clone();
        let chrome_copy_hover = self.hover_value("set:ext:copy-chrome");
        let edge_copy_hover = self.hover_value("set:ext:copy-edge");
        let download_hover = self.hover_value("set:ext:download");
        let clear_hover = self.hover_value("set:ext:clear");

        let mut open_ctl = h_flex().items_center().gap(px(6.));
        if ext_dir.is_some() {
            let fg = crate::palette::mix(s.text2, s.text_strong, ext_open_hover);
            open_ctl = open_ctl.child(
                button_shell(
                    &s,
                    "set:ext:open-dir",
                    SettingsButtonKind::Secondary,
                    ext_open_hover,
                    true,
                )
                .child(icon_el(IconName::FolderOpen, 12., fg))
                .child(crate::i18n::t("打开文件夹"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:ext:open-dir", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                    if let Some(dir) = &ext_dir_for_click {
                        reveal_in_file_manager(dir);
                    }
                })),
            );
        }
        {
            let fg = crate::palette::mix(s.text2, s.text_strong, download_hover);
            open_ctl = open_ctl.child(
                button_shell(&s, "set:ext:download", SettingsButtonKind::Ghost, download_hover, true)
                    .child(icon_el(IconName::ExternalLink, 12., fg))
                    .child(crate::i18n::t("下载最新包"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:ext:download", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.bg.send(crate::bg::Job::OpenUrl(
                            crate::whats_new::RELEASES_URL.to_string(),
                        ));
                        cx.notify();
                    })),
            );
        }

        let mut page_copy_ctl = h_flex().items_center().gap(px(4.));
        {
            let fg = crate::palette::mix(s.text2, s.text_strong, chrome_copy_hover);
            page_copy_ctl = page_copy_ctl.child(
                button_shell(
                    &s,
                    "set:ext:copy-chrome",
                    SettingsButtonKind::Ghost,
                    chrome_copy_hover,
                    true,
                )
                .child(icon_el(IconName::Copy, 11.5, fg))
                .child("Chrome")
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:ext:copy-chrome", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        "chrome://extensions".to_string(),
                    ));
                    this.show_notice(crate::i18n::t("已复制 chrome://extensions").into());
                    cx.notify();
                })),
            );
        }
        {
            let fg = crate::palette::mix(s.text2, s.text_strong, edge_copy_hover);
            page_copy_ctl = page_copy_ctl.child(
                button_shell(
                    &s,
                    "set:ext:copy-edge",
                    SettingsButtonKind::Ghost,
                    edge_copy_hover,
                    true,
                )
                .child(icon_el(IconName::Copy, 11.5, fg))
                .child("Edge")
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:ext:copy-edge", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        "edge://extensions".to_string(),
                    ));
                    this.show_notice(crate::i18n::t("已复制 edge://extensions").into());
                    cx.notify();
                })),
            );
        }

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
        let steps = v_flex()
            .px(px(12.))
            .py(px(8.))
            .gap(px(3.))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(s.text2)
            .child(crate::i18n::t("1. 打开 Chrome / Edge 扩展管理页并开启「开发者模式」"))
            .child(crate::i18n::t("2. 点「加载已解压的扩展程序」，选择 Fullfold 扩展文件夹"))
            .child(crate::i18n::t("3. 点工具栏 Fullfold 图标，点「请求连接桌面端」并在顶部点「允许」，或填入上方 6 位配对码"));

        let replay_hover = self.hover_value("set:ext:replay-guide");
        let replay_button = {
            let fg = crate::palette::mix(s.text2, s.text_strong, replay_hover);
            button_shell(&s, "set:ext:replay-guide", SettingsButtonKind::Secondary, replay_hover, true)
                .child(icon_el(IconName::BookOpen, 12., fg))
                .child(crate::i18n::t("重看教程"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:ext:replay-guide", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_extension_guide(true);
                    this.grid_focus.focus(window, cx);
                    cx.notify();
                }))
        };
        let install_rows = vec![
            setting_row(
                &s,
                crate::i18n::t("安装与连接教程"),
                Some(crate::i18n::t("分步查看加载扩展与配对说明").to_string()),
                replay_button,
            ),
            setting_row(
                &s,
                crate::i18n::t("扩展文件夹与安装指引"),
                None,
                open_ctl,
            ),
            setting_row(
                &s,
                crate::i18n::t("扩展管理页地址"),
                None,
                page_copy_ctl,
            ),
            steps,
            setting_row(
                &s,
                crate::i18n::t("已配对浏览器"),
                Some(if reports.is_empty() {
                    crate::i18n::t("暂无浏览器上报版本").to_string()
                } else {
                    crate::i18n::tf("{} 个浏览器上报过版本", &[("0", format!("{}", reports.len()))])
                }),
                if !reports.is_empty() || connected {
                    clear_button.into_any_element()
                } else {
                    div().into_any_element()
                },
            ),
        ];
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

    /// 移除单个浏览器的历史记录：只删记录，不撤销 token/授权，不影响其他浏览器。
    fn remove_extension_browser_record(&mut self, browser: &str, label: &str) {
        let bundled = crate::extension_version::bundled_version();
        let before = self.extension_reports_snapshot();
        let outdated_before = crate::extension_version::outdated_browsers(&before, bundled);
        let result = match &self.bridge {
            Some(handle) => handle.remove_extension_browser(browser),
            None => crate::extension_version::remove_report_record(browser),
        };
        match result {
            Ok(true) => {
                let live = self.bridge.as_ref().map(|handle| {
                    handle
                        .extension_info()
                        .browsers
                        .into_values()
                        .collect::<Vec<_>>()
                });
                let after = match live {
                    Some(reports) => reports,
                    None => {
                        self.extension_reports.retain(|r| r.browser != browser);
                        self.extension_reports.clone()
                    }
                };
                self.extension_reports = after.clone();
                let outdated_after = crate::extension_version::outdated_browsers(&after, bundled);
                if outdated_after != outdated_before {
                    self.notices.remove_card("extension-update");
                }
                let next_prompted = crate::extension_version::prompted_after_removal(
                    &outdated_before,
                    &outdated_after,
                    bundled,
                    self.settings.extension_prompted.as_deref(),
                );
                if self.settings.extension_prompted != next_prompted {
                    self.settings.extension_prompted = next_prompted;
                    crate::settings::save(&self.settings);
                }
                self.show_notice(
                    crate::extension_version::removed_record_copy(label, true).into(),
                );
            }
            Ok(false) => {
                // 该浏览器的记录本就不存在：同步实际缓存/视图，绝不报「已移除」。
                let actual = match &self.bridge {
                    Some(handle) => handle.extension_info().browsers.into_values().collect(),
                    None => crate::extension_version::load_reports(),
                };
                self.extension_reports = actual;
                self.show_notice(
                    crate::extension_version::removed_record_copy(label, false).into(),
                );
            }
            Err(error) => {
                self.show_notice(
                    crate::i18n::tf("移除记录失败：{error}", &[("error", error)]).into(),
                );
            }
        }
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
        let bundled = crate::extension_version::bundled_version();
        let sync = crate::extension_version::sync_after_clear(
            before,
            &after,
            auth_remaining,
            bundled,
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

    fn extension_reports_snapshot(&self) -> Vec<fullfold_bridge::ExtensionBrowserReport> {
        match &self.bridge {
            Some(handle) => handle.extension_info().browsers.into_values().collect(),
            None => self.extension_reports.clone(),
        }
    }
}
