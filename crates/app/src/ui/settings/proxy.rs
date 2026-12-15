//! 设置 → 高级：网络代理分组。

use super::rows::*;
use super::*;

use fullfold_core::net::ProxyMode;
use gpui_kit::component::input::{Input, InputState};

impl AppView {
    fn ensure_proxy_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Entity<InputState> {
        if self.proxy_input.is_none() {
            let initial = self.settings.proxy_url.clone();
            let input = cx.new(move |cx| {
                let mut state = InputState::new(window, cx).placeholder("http://127.0.0.1:7890");
                state.set_value(initial, window, cx);
                state
            });
            let observe = cx.observe(&input, |_, _, cx| cx.notify());
            self.subscriptions.push(observe);
            self.proxy_input = Some(input);
        }
        self.proxy_input
            .clone()
            .expect(crate::i18n::t("刚创建过的输入框必然存在"))
    }

    fn apply_proxy_mode(&mut self, mode: ProxyMode, cx: &mut Context<Self>) {
        self.settings.proxy_mode = mode.as_setting().to_string();
        if mode != ProxyMode::Manual {
            self.settings.proxy_url.clear();
        }
        self.presentation.settings_proxy_slide.set(
            proxy_mode_phase(mode),
            cx.reduce_motion(),
            Instant::now(),
        );
        self.video.proxy_result = None;
        self.save_preferences();
        cx.notify();
    }

    /// 设置 → 高级：「网络代理」分组（跟随系统 / 手动 / 直连 + 连通测试）。
    pub(super) fn render_proxy_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mode = ProxyMode::from_setting(&self.settings.proxy_mode);
        let config = self.settings.proxy_config();
        let resolved = fullfold_core::net::resolve(&config);

        let desc = match mode {
            ProxyMode::System => match resolved.ytdlp.as_deref() {
                Some(url) => crate::i18n::tf("已检测系统代理 {url}", &[("url", format!("{}", url))]),
                None => crate::i18n::t("未检测到系统代理，将直连").to_string(),
            },
            ProxyMode::Manual => crate::i18n::t("手动填写代理地址").to_string(),
            ProxyMode::Direct => crate::i18n::t("始终直连，不走任何代理").to_string(),
        };

        // 无槽文字轻选：代理模式不再铺满一条厚重灰槽。
        let mut modes = ghost_seg().flex_shrink_0();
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
                ghost_seg_option(&p, key, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.apply_proxy_mode(value, cx);
                    })),
            );
        }

        let has_result = self.video.proxy_result.is_some();
        let mut rows: Vec<Div> = Vec::new();
        rows.push(setting_row(&p, crate::i18n::t("代理模式"), Some(desc), modes, false));

        if mode == ProxyMode::Manual {
            let input = self.ensure_proxy_input(window, cx);
            let input_for_save = input.clone();
            let input_for_test = input.clone();
            let save_hover = self.hover_value("set:proxy:save");
            let test_hover = self.hover_value("set:proxy:test");
            let save_btn = small_button(&p, "set:proxy:save", crate::i18n::t("保存"), save_hover)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:proxy:save", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let url = input_for_save.read(cx).value().trim().to_string();
                    this.settings.proxy_mode = "manual".to_string();
                    this.settings.proxy_url = url;
                    this.video.proxy_result = None;
                    this.save_preferences();
                    this.show_notice(crate::i18n::t("代理设置已保存").into());
                    cx.notify();
                }));
            let test_btn = small_button(
                &p,
                "set:proxy:test",
                if self.video.proxy_testing {
                    crate::i18n::t("测试中…")
                } else {
                    crate::i18n::t("测试连接")
                },
                test_hover,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:proxy:test", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                // 测试前先落盘：测试按钮本身就是「保存并验证」。
                let url = input_for_test.read(cx).value().trim().to_string();
                this.settings.proxy_mode = "manual".to_string();
                this.settings.proxy_url = url;
                this.save_preferences();
                this.test_proxy(cx);
            }));
            let manual_row = h_flex()
                .items_center()
                .gap(px(8.))
                .py(px(11.))
                .when(!has_result, |d| d.pb(px(2.)))
                .when(has_result, |d| d.border_b_1().border_color(hairline(&p)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.border)
                        .flex()
                        .items_center()
                        .child(Input::new(&input).appearance(false)),
                )
                .child(save_btn)
                .child(test_btn);
            rows.push(manual_row);
        } else {
            let probe_hover = self.hover_value("set:proxy:probe");
            let test_btn = small_button(
                &p,
                "set:proxy:probe",
                if self.video.proxy_testing {
                    crate::i18n::t("测试中…")
                } else {
                    crate::i18n::t("测试连接")
                },
                probe_hover,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:proxy:probe", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.test_proxy(cx);
            }));
            rows.push(setting_row(
                &p,
                crate::i18n::t("连通性测试"),
                None,
                test_btn,
                !has_result,
            ));
        }

        if let Some(result) = self.video.proxy_result.clone() {
            let (text, color) = match result {
                Ok(text) => (text, ok_text(&p)),
                Err(reason) => (
                    crate::i18n::tf("连接失败：{reason}。检查代理地址与网络后重试；也可以先切到「直连」。", &[("reason", format!("{}", reason))]),
                    p.danger,
                ),
            };
            rows.push(
                div()
                    .pt(px(8.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(relative(1.45))
                            .text_color(color)
                            .child(text),
                    ),
            );
        }

        section(crate::i18n::t("网络代理"), &p, rows)
    }
}
