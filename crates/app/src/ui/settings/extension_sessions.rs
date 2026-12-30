//! 设置 → 浏览器插件：按浏览器列出连接状态与单独的「断开连接」入口。
//!
//! 连接状态来自桥里真实有效的 token 归属（`connected_browsers`），版本/最近连接
//! 来自浏览器上报记录；断开只吊销该浏览器的 token，不删除历史剪藏，也不清空
//! 浏览器记录、升级提示或其他浏览器的授权。

use std::collections::{BTreeMap, BTreeSet};

use super::rows::*;
use super::*;
use gpui_kit::prelude::FluentBuilder;

impl AppView {
    /// 渲染浏览器会话行：已连接的浏览器排在前面，逐条显示版本、状态与操作按钮。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_extension_browser_rows(
        &mut self,
        cx: &mut Context<Self>,
        s: &SettingsStyle,
        reports: &[fullfold_bridge::ExtensionBrowserReport],
        connected_browsers: &BTreeSet<String>,
        now: web_time::SystemTime,
        min_compatible: Option<&str>,
        bundled: Option<&str>,
    ) -> Vec<Div> {
        let p = self.palette;
        let mut merged: BTreeMap<String, (Option<fullfold_bridge::ExtensionBrowserReport>, bool)> =
            BTreeMap::new();
        for report in reports {
            merged.insert(report.browser.clone(), (Some(report.clone()), false));
        }
        for browser in connected_browsers {
            merged
                .entry(browser.clone())
                .or_insert((None, false))
                .1 = true;
        }
        let mut rows: Vec<(String, Option<fullfold_bridge::ExtensionBrowserReport>, bool)> =
            merged
                .into_iter()
                .map(|(browser, (report, connected))| (browser, report, connected))
                .collect();
        rows.sort_by(|(_, ra, ca), (_, rb, cb)| {
            cb.cmp(ca).then_with(|| match (ra, rb) {
                (Some(a), Some(b)) => b.seen_at.cmp(&a.seen_at),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
        });

        let mut out: Vec<Div> = Vec::new();
        for (browser, report, connected) in rows {
            let label = crate::extension_version::browser_label(&browser);
            let version = report.as_ref().and_then(|report| report.version.as_deref());
            let notice = crate::extension_version::browser_version_notice(
                version,
                bundled,
                min_compatible,
            );
            let stale = matches!(
                &notice,
                crate::extension_version::BrowserVersionNotice::Incompatible
            );
            let update_latest = match &notice {
                crate::extension_version::BrowserVersionNotice::UpdateAvailable { latest } => {
                    Some(latest.clone())
                }
                _ => None,
            };
            let version_text = match version {
                Some(version) => format!("v{version}"),
                None => crate::i18n::t("版本未知").to_string(),
            };
            let dot = if !connected {
                s.text2
            } else if stale {
                s.warn_text
            } else {
                s.ok_dot
            };
            let stale_text = warn_text(s);
            let status_text = if connected {
                crate::i18n::t("已连接")
            } else {
                crate::i18n::t("未连接")
            };
            let status_color = if connected { ok_text(s) } else { s.text2 };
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
                        .text_color(if connected && stale { stale_text } else { s.text2 })
                        .child(version_text),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(status_color)
                        .child(status_text),
                );
            if stale {
                title_row = title_row.child(
                    div()
                        .px(px(7.))
                        .py(px(1.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(crate::palette::alpha_mul(s.warn_text, 0.14))
                        .text_size(px(crate::ui::metrics::TEXT_BADGE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(stale_text)
                        .child(if version.is_some() {
                            crate::i18n::t("需更新")
                        } else {
                            crate::i18n::t("可能是旧版")
                        }),
                );
            } else if update_latest.is_some() {
                title_row = title_row.child(
                    div()
                        .px(px(7.))
                        .py(px(1.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(crate::palette::alpha_mul(s.text2, 0.10))
                        .text_size(px(crate::ui::metrics::TEXT_BADGE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text2)
                        .child(crate::i18n::t("可更新")),
                );
            }
            let detail = match report.as_ref() {
                Some(report) => {
                    let age = crate::extension_version::seen_age(now, report.seen_at);
                    crate::i18n::tf("最近连接 {age}", &[("age", format!("{}", age))])
                }
                None => crate::i18n::t("等待插件上报").to_string(),
            };
            let mut info = v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(title_row)
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(s.text2)
                        .child(detail),
                );

            // 版本提醒与连接状态分开显示：只有该浏览器上报的版本能决定提示是否消失。
            let update_key = format!("set:ext:update-toggle:{}", browser);
            let update_hover = self.hover_value(&update_key);
            let guide_open = self.window_controls.settings_ext_update.as_deref() == Some(browser.as_str());
            if stale {
                let min = min_compatible.unwrap_or_default();
                let toggle_browser = browser.clone();
                let hover_key = update_key.clone();
                let toggle = small_button(
                    s,
                    &update_key,
                    if guide_open {
                        crate::i18n::t("收起更新步骤")
                    } else {
                        crate::i18n::t("更新插件")
                    },
                    update_hover,
                )
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.window_controls.settings_ext_update =
                        if this.window_controls.settings_ext_update.as_deref()
                            == Some(toggle_browser.as_str())
                        {
                            None
                        } else {
                            Some(toggle_browser.clone())
                        };
                    this.window_controls.settings_ext_disconnect = None;
                    cx.notify();
                }));
                info = info.child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(stale_text)
                                .child(crate::i18n::tf(
                                    "{label} 插件需要更新",
                                    &[("label", label.clone())],
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(crate::i18n::tf(
                                    "最低兼容版本为 v{min}，当前无法剪藏。",
                                    &[("min", min.to_string())],
                                )),
                        )
                        .child(toggle),
                );
            } else if let Some(latest) = &update_latest {
                let toggle_browser = browser.clone();
                let hover_key = update_key.clone();
                let toggle = small_button(
                    s,
                    &update_key,
                    if guide_open {
                        crate::i18n::t("收起更新步骤")
                    } else {
                        crate::i18n::t("查看更新")
                    },
                    update_hover,
                )
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.window_controls.settings_ext_update =
                        if this.window_controls.settings_ext_update.as_deref()
                            == Some(toggle_browser.as_str())
                        {
                            None
                        } else {
                            Some(toggle_browser.clone())
                        };
                    this.window_controls.settings_ext_disconnect = None;
                    cx.notify();
                }));
                info = info.child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text)
                                .child(crate::i18n::tf(
                                    "插件可更新至 v{latest}",
                                    &[("latest", latest.clone())],
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(crate::i18n::t("当前版本仍可正常剪藏。")),
                        )
                        .child(toggle),
                );
            }

            let remove_key = format!("set:ext:remove:{}", browser);
            let remove_hover = self.hover_value(&remove_key);
            let remove_fg = crate::palette::mix(s.text2, s.text_strong, remove_hover);
            let remove_browser = browser.clone();
            let remove_label = label.clone();
            let hover_key = remove_key.clone();
            let remove_button = button_shell(
                s,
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

            let mut controls = h_flex().items_center().gap(px(4.));
            if connected {
                let disconnect_key = format!("set:ext:disconnect:{}", browser);
                let disconnect_hover = self.hover_value(&disconnect_key);
                let disconnect_fg = crate::palette::mix(s.text2, p.danger, disconnect_hover);
                let pending_browser = browser.clone();
                let hover_key = disconnect_key.clone();
                let focus = self.window_controls.disconnect_trigger.as_ref()
                    .filter(|(id, _)| id == &browser).map(|(_, f)| f.clone()).unwrap_or_else(|| cx.focus_handle());
                let disconnect_button = button_shell(
                    s,
                    &disconnect_key,
                    SettingsButtonKind::Ghost,
                    disconnect_hover,
                    true,
                )
                .track_focus(&focus)
                .text_color(p.danger)
                .child(icon_el(IconName::Link, 11.5, disconnect_fg))
                .child(crate::i18n::t("断开连接"))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.window_controls.disconnect_trigger = Some((pending_browser.clone(), focus.clone()));
                    this.window_controls.reveal_disconnect = true;
                    this.window_controls.settings_ext_disconnect = Some(pending_browser.clone());
                    cx.notify();
                }));
                controls = controls.child(disconnect_button);
            }
            controls = controls.child(remove_button);
            out.push(setting_row_custom(s, info, controls));
            if guide_open && (stale || update_latest.is_some()) {
                out.push(self.render_browser_update_guide(
                    s,
                    cx,
                    &label,
                    version,
                    bundled,
                    min_compatible,
                    stale,
                    update_latest.as_deref(),
                ));
            }
            if connected && self.window_controls.settings_ext_disconnect.as_ref() == Some(&browser) {
                let pending_browser = browser;
                let label = crate::extension_version::browser_label(&pending_browser);
                let title = crate::i18n::tf(
                    "断开 {label} 的连接？",
                    &[("label", label.clone())],
                );
                let body = crate::i18n::tf(
                    "断开后 {label} 将无法继续保存到 Fullfold；历史剪藏不会受影响，可随时重新配对。",
                    &[("label", label.clone())],
                );
                let cancel_key = "set:ext:disconnect-cancel";
                let confirm_key = "set:ext:disconnect-confirm";
                let cancel_hover = self.hover_value(cancel_key);
                let confirm_hover = self.hover_value(confirm_key);
                let cancel_button = button_shell(
                    s,
                    cancel_key,
                    SettingsButtonKind::Secondary,
                    cancel_hover,
                    true,
                )
                .child(crate::i18n::t("取消"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(cancel_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.window_controls.settings_ext_disconnect = None;
                    if let Some((_, trigger)) = &this.window_controls.disconnect_trigger {
                        trigger.focus(window, cx);
                    }
                    cx.notify();
                }));
                let confirm_button = button_shell(
                    s,
                    confirm_key,
                    SettingsButtonKind::Danger,
                    confirm_hover,
                    true,
                )
                .child(crate::i18n::t("确认断开"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(confirm_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let target_browser = pending_browser.clone();
                    let target_label = label.clone();
                    this.disconnect_extension_browser(&target_browser, &target_label);
                    cx.notify();
                }));
                let reveal = std::mem::take(&mut self.window_controls.reveal_disconnect);
                out.push(
                    v_flex().relative()
                        .when(reveal, |d| d.child(canvas(
                            |bounds, window, _| window.request_autoscroll(bounds),
                            |_, _, _, _| {},
                        ).absolute().inset_0().size_full()))
                        .px(px(12.))
                        .py(px(10.))
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(relative(1.5))
                                .text_color(s.text2)
                                .child(body),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .justify_end()
                                .gap(px(6.))
                                .child(cancel_button)
                                .child(confirm_button),
                        ),
                );
            }

        }
        out
    }

    /// 浏览器插件更新步骤：商店与手动安装分别说明，提示只在该浏览器上报新版后消失。
    #[allow(clippy::too_many_arguments)]
    fn render_browser_update_guide(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
        label: &str,
        version: Option<&str>,
        bundled: Option<&str>,
        min_compatible: Option<&str>,
        incompatible: bool,
        latest: Option<&str>,
    ) -> Div {
        let title = if incompatible {
            crate::i18n::tf("{label} 插件需要更新", &[("label", label.to_string())])
        } else {
            crate::i18n::tf(
                "将 {label} 插件更新至 v{latest}",
                &[
                    ("label", label.to_string()),
                    ("latest", latest.unwrap_or_default().to_string()),
                ],
            )
        };
        let status_line = match (version, bundled) {
            (Some(v), Some(b)) => crate::i18n::tf(
                "当前上报 v{version} / 随附版本 v{bundled}",
                &[("version", v.to_string()), ("bundled", b.to_string())],
            ),
            (Some(v), None) => crate::i18n::tf(
                "当前上报 v{version}（未找到随附版本）",
                &[("version", v.to_string())],
            ),
            (None, Some(b)) => crate::i18n::tf(
                "当前未上报版本 / 随附版本 v{bundled}",
                &[("bundled", b.to_string())],
            ),
            (None, None) => crate::i18n::t("当前未上报版本").to_string(),
        };
        let mut guide = v_flex().px(px(12.)).py(px(10.)).gap(px(6.)).child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if incompatible { warn_text(s) } else { s.text })
                .child(title),
        );
        if incompatible {
            let min = min_compatible.unwrap_or_default();
            guide = guide
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.45))
                        .text_color(s.text2)
                        .child(crate::i18n::tf(
                            "最低兼容版本为 v{min}，当前无法剪藏网页、图片和视频；配对连接和其他浏览器不受影响。",
                            &[("min", min.to_string())],
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(s.text2)
                        .child(status_line),
                );
        } else {
            guide = guide
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(s.text2)
                        .child(crate::i18n::t("当前版本仍可正常剪藏；更新只影响该浏览器。")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(s.text2)
                        .child(status_line),
                );
        }
        let offline_zip = self.extension_link_button(
            s,
            "set:ext:update-zip",
            crate::i18n::t("下载最新离线压缩包"),
            crate::extension_version::OFFLINE_EXTENSION_ZIP_URL,
            IconName::Download,
            SettingsButtonKind::Secondary,
            cx,
        );
        guide
            .child(
                v_flex()
                    .gap(px(3.))
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.text2)
                    .child(crate::i18n::t("如果通过商店安装，请在浏览器扩展管理页检查更新。"))
                    .child(crate::i18n::t(
                        "如果手动安装，请下载并解压新版离线包，替换原目录后重新加载。",
                    ))
                    .child(crate::i18n::t("只有收到新的版本信息后，更新提醒才会消失。")),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(offline_zip),
            )
    }

    /// 移除单个浏览器的历史记录：只删记录，不撤销 token/授权，不影响其他浏览器。
    pub(super) fn remove_extension_browser_record(&mut self, browser: &str, label: &str) {
        let min_compatible = Some(crate::extension_version::MIN_COMPATIBLE_VERSION);
        let before = self.extension_reports_snapshot();
        let incompatible_before =
            crate::extension_version::incompatible_browsers(&before, min_compatible);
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
                if self.window_controls.settings_ext_update.as_deref() == Some(browser) {
                    self.window_controls.settings_ext_update = None;
                }
                let incompatible_after =
                    crate::extension_version::incompatible_browsers(&after, min_compatible);
                if incompatible_after != incompatible_before {
                    self.notices.remove_card("extension-update");
                }
                let next_prompted = crate::extension_version::prompted_after_removal(
                    &incompatible_before,
                    &incompatible_after,
                    min_compatible,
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

    /// 单独断开某个浏览器：只吊销该浏览器的配对 token，保留历史记录、升级提示和其他浏览器。
    fn disconnect_extension_browser(&mut self, browser: &str, label: &str) {
        let result = match &self.bridge {
            Some(handle) => handle.revoke_browser_tokens(browser),
            None => Ok(false),
        };
        self.window_controls.settings_ext_disconnect = None;
        self.pair_conn_at = None;
        self.pair_connected = self.pair_connected_now();
        match result {
            Ok(true) => {
                self.show_notice(
                    crate::i18n::tf(
                        "已断开 {label} 的连接；历史剪藏不受影响，可随时重新配对",
                        &[("label", label.to_string())],
                    )
                    .into(),
                );
            }
            Ok(false) => {
                self.show_notice(
                    crate::i18n::tf(
                        "未找到 {label} 的已连接会话",
                        &[("label", label.to_string())],
                    )
                    .into(),
                );
            }
            Err(error) => {
                self.show_notice(
                    crate::i18n::tf(
                        "断开 {label} 失败：{error}",
                        &[("label", label.to_string()), ("error", error)],
                    )
                    .into(),
                );
            }
        }
    }

    pub(super) fn extension_reports_snapshot(
        &self,
    ) -> Vec<fullfold_bridge::ExtensionBrowserReport> {
        match &self.bridge {
            Some(handle) => handle.extension_info().browsers.into_values().collect(),
            None => self.extension_reports.clone(),
        }
    }
}
