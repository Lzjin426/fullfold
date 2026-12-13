//! Settings extension.

use super::*;

impl AppView {
    pub(super) fn render_settings_extension(&mut self, cx: &mut Context<Self>) -> Div {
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
            .when(!self.interaction.capture_hotkey_ok, |d| {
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
}
