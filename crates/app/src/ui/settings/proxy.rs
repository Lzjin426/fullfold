//! 设置 → 高级：网络代理分组（跟随系统 / 手动（地址 + 端口）/ 直连 + 校验与连通测试）。

use super::rows::*;
use super::*;

use fullfold_core::net::ProxyMode;
use gpui_kit::component::input::{Input, InputState};

/// 把手动代理 URL 拆回「地址（可带协议）」与「端口」；只认纯数字端口。
pub(super) fn split_proxy_url(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if raw.is_empty() {
        return (String::new(), String::new());
    }
    if let Some((host, port)) = raw.rsplit_once(':')
        && !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
    {
        return (host.to_string(), port.to_string());
    }
    (raw.to_string(), String::new())
}

/// 校验并组合手动代理地址与端口；返回可持久化的规范 URL。
pub(super) fn normalize_proxy_endpoint(host: &str, port: &str) -> Result<String, &'static str> {
    let host = host.trim();
    if host.is_empty() || host.chars().any(|c| c.is_whitespace()) {
        return Err("请输入有效地址");
    }
    let port_num: u16 = port
        .trim()
        .parse()
        .ok()
        .filter(|p| *p >= 1)
        .ok_or("端口范围为 1 至 65535")?;
    let (scheme, rest) = match host.split_once("://") {
        Some((scheme, rest)) => {
            let lower = scheme.to_ascii_lowercase();
            if !matches!(
                lower.as_str(),
                "http" | "https" | "socks5" | "socks4" | "socks"
            ) {
                return Err("请输入有效地址");
            }
            (format!("{lower}://"), rest)
        }
        None => ("http://".to_string(), host),
    };
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains(':')
        || rest.chars().any(|c| c.is_whitespace())
    {
        return Err("请输入有效地址");
    }
    Ok(format!("{scheme}{rest}:{port_num}"))
}

impl AppView {
    fn ensure_proxy_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (gpui_kit::Entity<InputState>, gpui_kit::Entity<InputState>) {
        if self.proxy_host_input.is_none() || self.proxy_port_input.is_none() {
            let (host, port) = split_proxy_url(&self.settings.proxy_url);
            let host_input = {
                let window = &mut *window;
                cx.new(move |cx| {
                    let mut state = InputState::new(window, cx).placeholder("127.0.0.1");
                    state.set_value(host, window, cx);
                    state
                })
            };
            let port_input = {
                let window = &mut *window;
                cx.new(move |cx| {
                    let mut state = InputState::new(window, cx).placeholder("7890");
                    state.set_value(port, window, cx);
                    state
                })
            };
            let observe_host = cx.observe(&host_input, |_, _, cx| cx.notify());
            let observe_port = cx.observe(&port_input, |_, _, cx| cx.notify());
            self.subscriptions.push(observe_host);
            self.subscriptions.push(observe_port);
            self.proxy_host_input = Some(host_input);
            self.proxy_port_input = Some(port_input);
        }
        (
            self.proxy_host_input.clone().expect("host input created"),
            self.proxy_port_input.clone().expect("port input created"),
        )
    }

    fn apply_proxy_mode(&mut self, mode: ProxyMode, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.proxy_mode = mode.as_setting().to_string();
        if mode != ProxyMode::Manual {
            self.settings.proxy_url.clear();
            // 代理输入框从渲染树卸载时归还主列表焦点，避免弹窗内 Esc / ⌘, 失灵。
            self.grid_focus.focus(window, cx);
        }
        self.proxy_input_error = None;
        self.presentation.settings_proxy_slide.set(
            proxy_mode_phase(mode),
            cx.reduce_motion() || !crate::motion::ui_motion_enabled(),
            Instant::now(),
        );
        self.video.proxy_request = None;
        self.video.proxy_result = None;
        self.save_preferences();
        cx.notify();
    }

    fn save_manual_proxy(
        &mut self,
        host_input: &gpui_kit::Entity<InputState>,
        port_input: &gpui_kit::Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> bool {
        let host = host_input.read(cx).value().to_string();
        let port = port_input.read(cx).value().to_string();
        match normalize_proxy_endpoint(&host, &port) {
            Ok(url) => {
                self.proxy_input_error = None;
                self.settings.proxy_mode = "manual".to_string();
                self.settings.proxy_url = url;
                self.video.proxy_request = None;
                self.video.proxy_result = None;
                self.save_preferences();
                true
            }
            Err(error) => {
                self.proxy_input_error = Some(error);
                false
            }
        }
    }

    /// 设置 → 高级：「网络代理」分组（跟随系统 / 手动 / 直连 + 地址端口校验 + 连通测试）。
    pub(super) fn render_proxy_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let mode = ProxyMode::from_setting(&self.settings.proxy_mode);
        let config = self.settings.proxy_config();
        let resolved = fullfold_core::net::resolve(&config);

        let mode_status = match mode {
            ProxyMode::System => match resolved.ytdlp.as_deref() {
                Some(url) => crate::i18n::tf(
                    "使用系统网络设置 · 已检测 {url}",
                    &[("url", format!("{}", url))],
                ),
                None => crate::i18n::t("使用系统网络设置（未检测到系统代理，将直连）").to_string(),
            },
            ProxyMode::Manual => crate::i18n::t("使用上方填写的服务器地址与端口").to_string(),
            ProxyMode::Direct => crate::i18n::t("不使用代理，始终直连").to_string(),
        };

        let mut modes = neutral_seg(&s);
        for (value, label) in [
            (ProxyMode::System, crate::i18n::t("跟随系统")),
            (ProxyMode::Manual, crate::i18n::t("手动")),
            (ProxyMode::Direct, crate::i18n::t("直连")),
        ] {
            let active = mode == value;
            let key = match value {
                ProxyMode::System => "set:proxy:system",
                ProxyMode::Manual => "set:proxy:manual",
                ProxyMode::Direct => "set:proxy:direct",
            };
            let hover = self.hover_value(key);
            modes = modes.child(
                neutral_seg_option(&s, key, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.apply_proxy_mode(value, window, cx);
                    })),
            );
        }
        let mode_row = setting_row(&s, crate::i18n::t("代理模式"), None, modes);
        let mut rows: Vec<Div> = vec![mode_row];

        if mode == ProxyMode::Manual {
            let (host_input, port_input) = self.ensure_proxy_inputs(window, cx);
            let host_save = host_input.clone();
            let port_save = port_input.clone();
            let save_hover = self.hover_value("set:proxy:save");
            let save_btn = small_button(&s, "set:proxy:save", crate::i18n::t("保存"), save_hover)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:proxy:save", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.save_manual_proxy(&host_save, &port_save, cx) {
                        this.show_notice(crate::i18n::t("代理设置已保存").into());
                    }
                    cx.notify();
                }));
            let fields = h_flex()
                .items_center()
                .gap(px(8.))
                .py(px(12.))
                .child(
                    input_shell(&s, ControlWidth::Auto)
                        .flex_1()
                        .child(Input::new(&host_input).appearance(false)),
                )
                .child(
                    div().w(px(92.)).flex_shrink_0().child(
                        input_shell(&s, ControlWidth::Auto)
                            .child(Input::new(&port_input).appearance(false)),
                    ),
                )
                .child(save_btn);
            rows.push(fields);
            if let Some(error) = self.proxy_input_error {
                rows.push(
                    div()
                        .pb(px(8.))
                        .pl(px(1.))
                        .text_size(px(11.5))
                        .text_color(p.danger)
                        .child(crate::i18n::t(error)),
                );
            }
        }

        // 连接测试行：副文案显示模式说明或真实测试结果，右侧测试按钮。
        let testing = self.video.proxy_request.is_some();
        let (status_text, status_color) = if testing {
            (crate::i18n::t("正在测试连接…").to_string(), s.text2)
        } else {
            match self.video.proxy_result.clone() {
                Some(Ok(text)) => (text, ok_text(&s)),
                Some(Err(reason)) => (
                    crate::i18n::tf("连接失败：{reason}", &[("reason", format!("{}", reason))]),
                    p.danger,
                ),
                None => (mode_status.clone(), s.text2),
            }
        };
        let status_text = if self.video.proxy_result.is_some() {
            let target = if mode == ProxyMode::Manual { &config.manual_url } else { &mode_status };
            format!("{target} · {status_text}")
        } else { status_text };
        let test_hover = self.hover_value("set:proxy:test");
        let host_for_test = self.proxy_host_input.clone();
        let port_for_test = self.proxy_port_input.clone();
        let test_btn = small_button(
            &s,
            "set:proxy:test",
            if testing {
                crate::i18n::t("测试中…")
            } else {
                crate::i18n::t("测试连接")
            },
            test_hover,
        )
        .when(testing, |b| b.opacity(0.5))
        .when(!testing, |b| b.on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:proxy:test", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if this.video.proxy_request.is_some() { return; }
            if mode == ProxyMode::Manual {
                let (Some(host), Some(port)) = (&host_for_test, &port_for_test) else {
                    return;
                };
                if !this.save_manual_proxy(host, port, cx) {
                    cx.notify();
                    return;
                }
            }
            this.test_proxy(cx);
        })));
        let test_info = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(crate::i18n::t("连接测试")),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(status_color)
                    .child(status_text),
            );
        rows.push(setting_row_custom(&s, test_info, test_btn));

        section(crate::i18n::t("网络代理"), &s, rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_proxy_endpoint, split_proxy_url};

    #[test]
    fn split_and_normalize_manual_proxy_endpoint() {
        assert_eq!(
            split_proxy_url("http://127.0.0.1:7890"),
            ("http://127.0.0.1".to_string(), "7890".to_string())
        );
        assert_eq!(
            split_proxy_url("127.0.0.1:7890"),
            ("127.0.0.1".to_string(), "7890".to_string())
        );
        assert_eq!(
            normalize_proxy_endpoint("127.0.0.1", "7890").unwrap(),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            normalize_proxy_endpoint("socks5://Proxy.Local", "1080").unwrap(),
            "socks5://Proxy.Local:1080"
        );
        assert_eq!(
            normalize_proxy_endpoint("http://127.0.0.1", "7890").unwrap(),
            "http://127.0.0.1:7890"
        );
        assert!(normalize_proxy_endpoint("", "7890").is_err());
        assert!(normalize_proxy_endpoint("bad host", "7890").is_err());
        assert!(normalize_proxy_endpoint("127.0.0.1", "0").is_err());
        assert!(normalize_proxy_endpoint("127.0.0.1", "70000").is_err());
        assert!(normalize_proxy_endpoint("127.0.0.1", "abc").is_err());
        assert!(normalize_proxy_endpoint("ftp://host", "21").is_err());
    }
}
