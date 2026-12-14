//! 设置 → 高级：网络代理卡片。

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
            .expect("刚创建过的输入框必然存在")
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

    /// 设置 → 高级：「网络代理」卡（跟随系统 / 手动地址 / 直连 + 连通测试）。
    pub(super) fn render_proxy_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mode = ProxyMode::from_setting(&self.settings.proxy_mode);
        let config = self.settings.proxy_config();
        let resolved = fullfold_core::net::resolve(&config);

        let mut card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(8.))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("网络代理"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child("视频下载、抓图与引擎下载都走这里；跟随系统会自动读取本机代理设置。"),
                    ),
            );

        let proxy_slide = self.presentation.settings_proxy_slide.value(Instant::now());
        let mut modes = seg_trough_shell(&p).w_full();
        for (ix, (value, label)) in [
            (ProxyMode::System, "跟随系统"),
            (ProxyMode::Manual, "手动"),
            (ProxyMode::Direct, "直连"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = mode == value;
            let key = match value {
                ProxyMode::System => "set:proxy:system",
                ProxyMode::Manual => "set:proxy:manual",
                ProxyMode::Direct => "set:proxy:direct",
            };
            let mut tab = div()
                .id(key)
                .relative()
                .flex_1()
                .min_w(px(0.))
                .h(px(26.))
                .rounded(px(crate::palette::concentric_radius(
                    crate::palette::RADIUS_TROUGH,
                    2.0,
                )))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(seg_label_tint(
                    p.text,
                    p.text_secondary,
                    ix,
                    proxy_slide,
                    3,
                ));
            if ix == 0 {
                tab = tab.child(seg_slide_thumb(
                    &p,
                    proxy_slide,
                    3,
                    2.0,
                    crate::palette::RADIUS_TROUGH,
                ));
            }
            tab = tab
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.apply_proxy_mode(value, cx);
                }));
            modes = modes.child(tab);
        }
        card = card.child(modes);

        if mode == ProxyMode::Manual {
            let input = self.ensure_proxy_input(window, cx);
            let input_for_save = input.clone();
            let input_for_test = input.clone();
            let save_hover = self.hover_value("set:proxy:save");
            let test_hover = self.hover_value("set:proxy:test");
            card = card.child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(p.raised)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .child(Input::new(&input).appearance(false)),
                    )
                    .child(
                        div()
                            .id("set:proxy:save")
                            .h(px(26.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(if save_hover > 0.01 { p.active } else { p.raised })
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(p.text)
                            .child("保存")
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
                                this.show_notice("代理设置已保存".into());
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("set:proxy:test")
                            .h(px(26.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(if test_hover > 0.01 { p.active } else { p.raised })
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(p.text)
                            .child(if self.video.proxy_testing {
                                "测试中…"
                            } else {
                                "测试连接"
                            })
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
                            })),
                    ),
            );
        } else {
            // 跟随系统 / 直连：只给只读的「当前生效」提示。
            let text = match mode {
                ProxyMode::System => match resolved.ytdlp.as_deref() {
                    Some(url) => format!("已检测到系统代理：{url}"),
                    None => "未检测到系统代理，将直连（可切到「手动」填写地址）。".to_string(),
                },
                ProxyMode::Direct => "始终直连，不走任何代理。".to_string(),
                ProxyMode::Manual => String::new(),
            };
            if mode == ProxyMode::System {
                card = card.child(
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child(text),
                        )
                        .child(
                            div()
                                .id("set:proxy:probe")
                                .h(px(26.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .bg(alpha_mul(p.hover, self.hover_value("set:proxy:probe")))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(p.text_secondary)
                                .child(if self.video.proxy_testing {
                                    "测试中…"
                                } else {
                                    "测试连接"
                                })
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:proxy:probe",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.test_proxy(cx);
                                })),
                        ),
                );
            } else {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child(text),
                );
            }
        }

        if let Some(result) = self.video.proxy_result.clone() {
            let green = hsla(142. / 360., 0.65, 0.38, 1.);
            match result {
                Ok(text) => {
                    card = card.child(
                        div().text_size(px(11.)).text_color(green).child(text),
                    );
                }
                Err(reason) => {
                    card = card.child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.danger)
                            .child(format!(
                                "连接失败：{reason}。检查代理地址与网络后重试；也可以先切到「直连」。"
                            )),
                    );
                }
            }
        }

        card
    }
}
