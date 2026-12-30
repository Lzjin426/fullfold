//! 设置 → 浏览器插件：连接 / 版本 / 当前库真实状态概览与管理入口。

use super::rows::*;
use super::*;

impl AppView {
    /// 浏览器插件概览（场景 47）：连接 / 版本 / 当前库真实状态 + 管理入口。
    pub(super) fn render_extension_overview(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let connected = self.pair_connected;
        let mut reports: Vec<fullfold_bridge::ExtensionBrowserReport> = match &self.bridge {
            Some(handle) => handle.extension_info().browsers.into_values().collect(),
            None => self.extension_reports.clone(),
        };
        reports.sort_by(|a, b| b.seen_at.cmp(&a.seen_at));
        let bundled = crate::extension_version::bundled_version();
        let min_compatible = crate::extension_version::MIN_COMPATIBLE_VERSION;
        let incompatible = crate::extension_version::incompatible_browsers(
            &reports,
            Some(min_compatible),
        );
        let update_available = crate::extension_version::update_available_browsers(
            &reports,
            Some(min_compatible),
            bundled,
        );
        let lib_name = self
            .lib
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| crate::i18n::t("未打开储存库").to_string());
        let connected_browsers: Vec<String> = match &self.bridge {
            Some(handle) => handle.connected_browsers(),
            None => Vec::new(),
        };
        let browser = (!connected_browsers.is_empty()).then(|| {
            connected_browsers
                .iter()
                .map(|browser| match reports
                    .iter()
                    .find(|report| &report.browser == browser)
                    .and_then(|report| report.version.as_deref())
                {
                    Some(version) => format!(
                        "{} v{version}",
                        crate::extension_version::browser_label(browser)
                    ),
                    None => crate::extension_version::browser_label(browser),
                })
                .collect::<Vec<_>>()
                .join("、")
        });
        let mut desc_parts: Vec<String> = Vec::new();
        if let Some(label) = browser {
            desc_parts.push(label);
        }
        if let Some(v) = bundled {
            desc_parts.push(format!("v{v}"));
        }
        desc_parts.push(crate::i18n::tf("当前库「{lib}」", &[("lib", lib_name)]));
        let manage_hover = self.hover_value("set:ext:manage");
        let manage_btn = small_button(&s, "set:ext:manage", crate::i18n::t("管理"), manage_hover)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:ext:manage", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.window_controls.settings_ext_manage = true;
                cx.notify();
            }));
        let conn_row = setting_row_custom(
            &s,
            app_row_info_icon(
                &s,
                IconName::Globe,
                crate::i18n::t("Fullfold 捕获"),
                [desc_parts.join(" · ")],
            ),
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(status_dot_label(
                    &s,
                    if connected {
                        crate::i18n::t("已配对")
                    } else {
                        crate::i18n::t("未配对")
                    },
                    connected,
                ))
                .child(manage_btn),
        );

        let pair_desc = match &self.bridge {
            None => crate::i18n::t("插件连接服务未启动").to_string(),
            Some(handle) => {
                let snap = handle.pair_code();
                if snap.used {
                    crate::i18n::t("配对码已使用，进入管理可重新生成").to_string()
                } else if snap.expires_in.as_secs() == 0 {
                    crate::i18n::t("配对码已过期，进入管理可重新生成").to_string()
                } else {
                    let left = snap.expires_in.as_secs();
                    crate::i18n::tf(
                        "当前配对码有效 · 剩余 {0}:{1}",
                        &[
                            ("0", format!("{}", left / 60)),
                            ("1", format!("{:02}", left % 60)),
                        ],
                    )
                }
            }
        };
        let view_hover = self.hover_value("set:ext:view-pair");
        let pair_row = setting_row(
            &s,
            crate::i18n::t("配对码"),
            Some(pair_desc),
            small_button(&s, "set:ext:view-pair", crate::i18n::t("查看"), view_hover)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:ext:view-pair", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.window_controls.settings_ext_manage = true;
                    cx.notify();
                })),
        );

        let version_desc = match bundled {
            Some(v) => crate::i18n::tf(
                "内置最新 v{v} · 兼容线 v{min}",
                &[("v", format!("{}", v)), ("min", min_compatible.to_string())],
            ),
            None => crate::i18n::t("未找到随应用分发的插件").to_string(),
        };
        let (version_state, version_ok) = if !incompatible.is_empty() {
            (crate::i18n::t("需更新"), false)
        } else if !update_available.is_empty() {
            (crate::i18n::t("可更新"), false)
        } else if reports.is_empty() {
            (crate::i18n::t("暂无浏览器上报"), false)
        } else {
            (crate::i18n::t("兼容"), true)
        };
        let pending_guide = incompatible
            .first()
            .map(|browser| browser.browser.clone())
            .or_else(|| update_available.first().map(|browser| browser.browser.clone()));
        let update_hover = self.hover_value("set:ext:view-version");
        let version_action_label = if pending_guide.is_some() {
            crate::i18n::t("查看更新")
        } else {
            crate::i18n::t("安装与升级")
        };
        let version_row = setting_row_custom(
            &s,
            row_info(&s, crate::i18n::t("插件版本与升级"), Some(version_desc)),
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(status_dot_label(&s, version_state, version_ok))
                .child(
                    small_button(
                        &s,
                        "set:ext:view-version",
                        version_action_label,
                        update_hover,
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:ext:view-version", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.window_controls.settings_ext_manage = true;
                        if pending_guide.is_some() {
                            this.window_controls.settings_ext_update = pending_guide.clone();
                        }
                        cx.notify();
                    })),
                ),
        );

        let section = section(
            crate::i18n::t("浏览器连接"),
            &s,
            vec![conn_row, pair_row, version_row],
        );
        v_flex()
            .gap(px(SECTION_GAP))
            .child(section)
            .child(muted_note(
                &s,
                crate::i18n::t(
                    "配对码、浏览器记录、版本提醒与安装教程已收进「管理」，状态均来自真实探测。",
                ),
            ))
    }
}
