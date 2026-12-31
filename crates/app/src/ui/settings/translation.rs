//! 设置 › 翻译与 AI：默认翻译引擎（免费极速机翻 / DeepL API / AI 大模型）与阅读导出偏好。

use fullfold_core::translate::{
    AiPreset, DeeplPlan, EngineKind, FreeChannel, TARGET_LANGUAGES,
};

use gpui_kit::component::input::{Input, InputState};

use crate::palette::Palette;
use super::rows::*;
use super::*;

/// DeepL API Key 官方申请入口（设置 › 翻译与 AI）。
pub(crate) const DEEPL_API_KEY_URL: &str = "https://www.deepl.com/pro-api";
/// 申请入口中文源文案；英文译文见 i18n 词典。
pub(crate) const DEEPL_API_KEY_LINK_LABEL: &str = "去 DeepL 申请 API Key";

/// 申请入口展示文案与打开目标（单一真相源，设置页与回归测试共用）。
pub(crate) fn deepl_api_key_link() -> (&'static str, &'static str) {
    (crate::i18n::t(DEEPL_API_KEY_LINK_LABEL), DEEPL_API_KEY_URL)
}

fn radio_dot(p: &Palette, s: &SettingsStyle, active: bool) -> Div {
    with_hairline_border(
        div()
            .w(px(15.))
            .h(px(15.))
            .flex_shrink_0()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center(),
        if active { p.accent } else { s.border_soft },
    )
    .when(active, |d| {
        d.child(div().w(px(8.)).h(px(8.)).rounded_full().bg(p.accent))
    })
}

/// 设置表单标签列与控件间距（8 属于设计间距档）。
pub(crate) const FIELD_GAP: f32 = 8.;

/// 设置表单标签列宽：按当前语言最长标签定宽（中文 56 / 英文 80），避免短标签留大片死空白。
pub(crate) fn field_label_width(lang: crate::i18n::Lang) -> f32 {
    match lang {
        crate::i18n::Lang::En => 80.0,
        _ => 56.0,
    }
}

fn field_label_width_now() -> f32 {
    field_label_width(crate::i18n::lang())
}

/// 标签列 + 间距，供辅助链接与测试连接行与控件左缘对齐。
pub(super) fn field_control_inset() -> f32 {
    field_label_width_now() + FIELD_GAP
}

pub(super) fn field_line(label: &str, s: &SettingsStyle, control: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .gap(px(FIELD_GAP))
        .py(px(5.))
        .child(
            div()
                .w(px(field_label_width_now()))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(s.text2)
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w(px(0.)).flex().child(control))
}

impl AppView {
    fn ensure_translation_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preset = AiPreset::from_wire(&self.settings.translation.ai_preset);
        if self.translation.deepl_key_input.is_none() {
            let initial = self.translation.secrets.deepl_key.clone();
            let w = &mut *window;
            let input = cx.new(|cx| {
                let mut st = InputState::new(w, cx)
                    .masked(true)
                    .placeholder(crate::i18n::t("粘贴 DeepL API Key"));
                st.set_value(initial, w, cx);
                st
            });
            let sub = cx.observe(&input, |this, input, cx| {
                let v = input.read(cx).value().trim().to_string();
                if this.translation.secrets.deepl_key != v {
                    this.translation.secrets.deepl_key = v;
                    this.save_translation_secrets();
                    cx.notify();
                }
            });
            self.subscriptions.push(sub);
            self.translation.deepl_key_input = Some(input);
        }
        if self.translation.ai_key_input.is_none() {
            let initial = self.translation.secrets.ai_key(preset).to_string();
            let w = &mut *window;
            let input = cx.new(|cx| {
                let mut st = InputState::new(w, cx)
                    .masked(true)
                    .placeholder(crate::i18n::t("粘贴 API Key（仅保存在本机）"));
                st.set_value(initial, w, cx);
                st
            });
            let sub = cx.observe(&input, |this, input, cx| {
                let v = input.read(cx).value().trim().to_string();
                let preset = AiPreset::from_wire(&this.settings.translation.ai_preset);
                if this.translation.secrets.ai_key(preset) != v {
                    this.translation.secrets.set_ai_key(preset, &v);
                    this.save_translation_secrets();
                    cx.notify();
                }
            });
            self.subscriptions.push(sub);
            self.translation.ai_key_input = Some(input);
        }
        if self.translation.ai_base_input.is_none() {
            let initial = self.settings.translation.ai_base_url.clone();
            let w = &mut *window;
            let input = cx.new(|cx| {
                let mut st = InputState::new(w, cx).placeholder("https://api.example.com/v1");
                st.set_value(initial, w, cx);
                st
            });
            let sub = cx.observe(&input, |this, input, cx| {
                let v = input.read(cx).value().trim().to_string();
                if this.settings.translation.ai_base_url != v {
                    this.settings.translation.ai_base_url = v;
                    this.translation.test.result = None;
                    this.save_preferences();
                    cx.notify();
                }
            });
            self.subscriptions.push(sub);
            self.translation.ai_base_input = Some(input);
        }
        if self.translation.ai_model_input.is_none() {
            let initial = self.settings.translation.ai_model.clone();
            let w = &mut *window;
            let input = cx.new(|cx| {
                let mut st = InputState::new(w, cx).placeholder(crate::i18n::t("模型名"));
                st.set_value(initial, w, cx);
                st
            });
            let sub = cx.observe(&input, |this, input, cx| {
                let v = input.read(cx).value().trim().to_string();
                if this.settings.translation.ai_model != v {
                    this.settings.translation.ai_model = v;
                    this.translation.test.result = None;
                    this.save_preferences();
                    cx.notify();
                }
            });
            self.subscriptions.push(sub);
            self.translation.ai_model_input = Some(input);
        }
    }

    fn sync_translation_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preset = AiPreset::from_wire(&self.settings.translation.ai_preset);
        let ai_key = self.translation.secrets.ai_key(preset).to_string();
        let deepl_key = self.translation.secrets.deepl_key.clone();
        let base = self.settings.translation.ai_base_url.clone();
        let model = self.settings.translation.ai_model.clone();
        let pairs = [
            (self.translation.deepl_key_input.clone(), deepl_key),
            (self.translation.ai_key_input.clone(), ai_key),
            (self.translation.ai_base_input.clone(), base),
            (self.translation.ai_model_input.clone(), model),
        ];
        for (input, value) in pairs {
            if let Some(input) = input {
                if input.read(cx).value() != value {
                    input.update(cx, |st, cx| st.set_value(value, window, cx));
                }
            }
        }
    }

    fn engine_radio_row(
        &self,
        s: &SettingsStyle,
        id: &str,
        kind: EngineKind,
        title: String,
        desc: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let active = self.settings.translation.engine_kind() == kind;
        setting_row_clickable_custom(
            s,
            id,
            row_info(s, title, Some(desc)),
            radio_dot(&p, s, active),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if this.settings.translation.engine_kind() != kind {
                this.update_translation_settings(
                    |t| {
                        t.engine = kind.as_str().to_string();
                    },
                    cx,
                );
            }
            cx.notify();
        }))
    }

    fn test_connection_row(
        &self,
        s: &SettingsStyle,
        configured: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let pending = self.translation.test.pending;
        let hover = self.hover_value("set:tr:test");
        let result_text = if pending {
            Some((crate::i18n::t("正在测试连接…").to_string(), s.text2))
        } else {
            match &self.translation.test.result {
                Some(Ok(text)) => Some((text.clone(), ok_text(s))),
                Some(Err(err)) => Some((err.clone(), p.danger)),
                None => None,
            }
        };
        let mut row = h_flex()
            .w_full()
            .items_center()
            .gap(px(FIELD_GAP))
            .pl(px(field_control_inset()))
            .pt(px(6.))
            .child(
                small_button(
                    s,
                    "set:tr:test",
                    if pending {
                        crate::i18n::t("测试中…")
                    } else {
                        crate::i18n::t("测试连接")
                    },
                    if configured && !pending { hover } else { 0.0 },
                )
                .when(!configured || pending, |d| d.opacity(0.55))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:tr:test", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let configured = this
                        .translation
                        .secrets
                        .is_configured(&this.settings.translation);
                    if configured && !this.translation.test.pending {
                        this.translation_test_connection();
                        cx.notify();
                    }
                })),
            );
        if let Some((text, color)) = result_text {
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.5))
                    .text_color(color)
                    .child(text),
            );
        }
        row
    }

    pub(super) fn select_dropdown(
        &self,
        s: &SettingsStyle,
        id: &str,
        trigger_key: &str,
        label: String,
        open: bool,
        options: Vec<(String, String, bool)>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = if open { 1.0 } else { self.hover_value(trigger_key) };
        let trigger_owned = trigger_key.to_string();
        let trigger_hover = trigger_owned.clone();
        let id_owned = id.to_string();
        let mut ctl = div().relative().flex().child(
            select_trigger(s, trigger_key, label, hover)
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&trigger_hover, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_translation_dropdown(&id_owned, cx);
                })),
        );
        if open {
            let mut rows = Vec::new();
            for (value, text, active) in options {
                let key = format!("{trigger_key}:opt:{value}");
                let opt_hover = self.hover_value(&key);
                let value_for_click = value.clone();
                let id_for_click = id.to_string();
                let key_for_hover = key.clone();
                rows.push(
                    select_option_row(s, &key, text, active, opt_hover)
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key_for_hover, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.choose_translation_dropdown(&id_for_click, &value_for_click, window, cx);
                        })),
                );
            }
            ctl = ctl.child(select_popover(s, rows));
        }
        ctl.id(format!("set:tr:dd:{id}"))
    }

    fn secret_input(
        &mut self,
        s: &SettingsStyle,
        id: &str,
        input: &gpui_kit::Entity<InputState>,
        visible: bool,
        ai: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id_owned = id.to_string();
        let hover_id = id_owned.clone();
        h_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(6.))
            .child(
                input_shell(s, ControlWidth::Auto)
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(input).appearance(false)),
            )
            .child(
                ghost_button(
                    s,
                    &id_owned,
                    if visible { crate::i18n::t("隐藏") } else { crate::i18n::t("显示") },
                    self.hover_value(&id_owned),
                )
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&hover_id, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let next = if ai {
                        this.translation.ai_key_visible = !this.translation.ai_key_visible;
                        this.translation.ai_key_visible
                    } else {
                        this.translation.deepl_key_visible = !this.translation.deepl_key_visible;
                        this.translation.deepl_key_visible
                    };
                    let ent = if ai {
                        this.translation.ai_key_input.clone()
                    } else {
                        this.translation.deepl_key_input.clone()
                    };
                    if let Some(ent) = ent {
                        ent.update(cx, |st, cx| st.set_masked(!next, window, cx));
                    }
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    pub(crate) fn toggle_translation_dropdown(&mut self, id: &str, cx: &mut Context<Self>) {
        match id {
            "lang" => {
                let next = !self.translation.lang_dropdown_open;
                self.translation.lang_dropdown_open = next;
                self.translation.preset_dropdown_open = false;
            }
            "preset" => {
                let next = !self.translation.preset_dropdown_open;
                self.translation.preset_dropdown_open = next;
                self.translation.lang_dropdown_open = false;
            }
            "channel" => {
                self.translation.transient_channel_open =
                    !self.translation.transient_channel_open;
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn choose_translation_dropdown(
        &mut self,
        id: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            "lang" => {
                self.translation.lang_dropdown_open = false;
                self.update_translation_settings(
                    |t| t.target_lang = value.to_string(),
                    cx,
                );
            }
            "preset" => {
                self.translation.preset_dropdown_open = false;
                let preset = AiPreset::from_wire(value);
                let mut settings = self.settings.translation.clone();
                crate::state::translation::TranslationState::apply_preset_defaults(
                    &mut settings,
                    preset,
                );
                self.update_translation_settings(
                    |t| {
                        t.ai_preset = settings.ai_preset;
                        t.ai_base_url = settings.ai_base_url;
                        t.ai_model = settings.ai_model;
                    },
                    cx,
                );
                self.translation.test.result = None;
                self.sync_translation_inputs(window, cx);
            }
            "channel" => {
                self.translation.transient_channel_open = false;
                self.update_translation_settings(
                    |t| t.free_channel = value.to_string(),
                    cx,
                );
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn render_settings_translation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.ensure_translation_inputs(window, cx);
        self.sync_translation_inputs(window, cx);
        if self.translation.cache_usage.is_none() && !self.translation.cache_pending {
            self.translation_request_cache_info();
        }
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let settings = self.settings.translation.clone();
        let kind = settings.engine_kind();
        let configured = self.translation.secrets.is_configured(&settings);

        // ---------- 分组 1：默认翻译引擎 ----------
        let mut engine_rows: Vec<Div> = Vec::new();
        let free_desc = crate::i18n::t("免配置、开箱即用；Google 与微软 Edge 免费通道自动回退").to_string();
        let deepl_desc = crate::i18n::t("自带 DeepL API Key，术语与长句更稳定").to_string();
        let ai_desc = crate::i18n::t("OpenAI 兼容接口：DeepSeek / OpenAI / Gemini / 本地 Ollama 等").to_string();
        engine_rows.push(div().child(self.engine_radio_row(
            &s,
            "set:tr:eng:free",
            EngineKind::Free,
            crate::i18n::t("免费极速机翻").to_string(),
            free_desc,
            cx,
        )));
        if kind == EngineKind::Free {
            let channel = FreeChannel::from_wire(&settings.free_channel);
            let label = match channel {
                FreeChannel::Auto => crate::i18n::t("自动（Google 优先，失败回退微软）"),
                FreeChannel::Microsoft => "Microsoft Edge",
                FreeChannel::Google => "Google",
            };
            let options = [FreeChannel::Auto, FreeChannel::Microsoft, FreeChannel::Google]
                .into_iter()
                .map(|c| {
                    (
                        c.as_str().to_string(),
                        match c {
                            FreeChannel::Auto => crate::i18n::t("自动（Google 优先，失败回退微软）"),
                            FreeChannel::Microsoft => "Microsoft Edge",
                            FreeChannel::Google => "Google",
                        }
                        .to_string(),
                        c == channel,
                    )
                })
                .collect();
            let dd = self.select_dropdown(
                &s,
                "channel",
                "set:tr:channel",
                label.to_string(),
                self.translation.transient_channel_open,
                options,
                cx,
            );
            engine_rows.push(
                div()
                    .w_full()
                    .pb(px(9.))
                    .child(field_line(crate::i18n::t("免费通道"), &s, dd)),
            );
        }

        engine_rows.push(div().child(self.engine_radio_row(
            &s,
            "set:tr:eng:deepl",
            EngineKind::Deepl,
            crate::i18n::t("DeepL API").to_string(),
            deepl_desc,
            cx,
        )));
        if kind == EngineKind::Deepl {
            let deepl_input_el: AnyElement = self
                .translation
                .deepl_key_input
                .clone()
                .map(|input| {
                    let visible = self.translation.deepl_key_visible;
                    self.secret_input(&s, "set:tr:deepl-eye", &input, visible, false, cx)
                })
                .unwrap_or_else(|| div().into_any_element());
            let plan = DeeplPlan::from_wire(&settings.deepl_plan);
            let mut plan_seg = neutral_seg(&s);
            for (val, label, id) in [
                (DeeplPlan::Free, crate::i18n::t("DeepL Free"), "set:tr:deepl:free"),
                (DeeplPlan::Pro, crate::i18n::t("DeepL Pro"), "set:tr:deepl:pro"),
            ] {
                let active = plan == val;
                let hover = self.hover_value(id);
                plan_seg = plan_seg.child(
                    neutral_seg_option(&s, id, label, active, hover)
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(id, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.update_translation_settings(
                                |t| t.deepl_plan = val.as_str().to_string(),
                                cx,
                            );
                            this.translation.test.result = None;
                        })),
                );
            }
            let test_row = self.test_connection_row(&s, configured, cx);
            let (deepl_link_label, deepl_link_url) = deepl_api_key_link();
            let deepl_get_key = h_flex()
                .w_full()
                .pl(px(field_control_inset()))
                .pb(px(2.))
                .child(
                    div()
                        .id("set:tr:deepl:get-key")
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .line_height(relative(1.4))
                        .text_color(p.accent)
                        .hover(|d| d.underline())
                        .child(deepl_link_label)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.bg
                                .send(crate::bg::Job::OpenUrl(deepl_link_url.to_string()));
                            cx.notify();
                        })),
                );
            engine_rows.push(
                v_flex()
                    .w_full()
                    .pb(px(9.))
                    .gap(px(2.))
                    .child(field_line(crate::i18n::t("API Key"), &s, deepl_input_el))
                    .child(deepl_get_key)
                    .child(field_line(crate::i18n::t("接口类型"), &s, plan_seg))
                    .child(muted_note(
                        &s,
                        crate::i18n::t("密钥仅保存在本机独立受限文件，界面默认掩码，不写入日志与诊断"),
                    ))
                    .child(test_row),
            );
        }

        engine_rows.push(div().child(self.engine_radio_row(
            &s,
            "set:tr:eng:ai",
            EngineKind::Ai,
            crate::i18n::t("AI 大模型").to_string(),
            ai_desc,
            cx,
        )));
        if kind == EngineKind::Ai {
            let preset = AiPreset::from_wire(&settings.ai_preset);
            let preset_options = AiPreset::ALL
                .into_iter()
                .map(|p| (p.as_str().to_string(), p.label().to_string(), p == preset))
                .collect();
            let preset_dd = self.select_dropdown(
                &s,
                "preset",
                "set:tr:preset",
                preset.label().to_string(),
                self.translation.preset_dropdown_open,
                preset_options,
                cx,
            );
            let base_el: AnyElement = if let Some(input) = self.translation.ai_base_input.clone() {
                input_shell(&s, ControlWidth::Auto)
                    .w_full()
                    .child(Input::new(&input).appearance(false))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            let model_el: AnyElement = if let Some(input) = self.translation.ai_model_input.clone() {
                input_shell(&s, ControlWidth::Auto)
                    .w_full()
                    .child(Input::new(&input).appearance(false))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            let mut form = v_flex()
                .w_full()
                .pb(px(9.))
                .gap(px(2.))
                .child(field_line(crate::i18n::t("服务商"), &s, preset_dd))
                .child(field_line("Base URL", &s, base_el))
                .child(field_line(crate::i18n::t("模型"), &s, model_el));
            if preset.needs_api_key() {
                let visible = self.translation.ai_key_visible;
                let key_el: AnyElement = self
                    .translation
                    .ai_key_input
                    .clone()
                    .map(|input| self.secret_input(&s, "set:tr:ai-eye", &input, visible, true, cx))
                    .unwrap_or_else(|| div().into_any_element());
                form = form.child(field_line(crate::i18n::t("API Key"), &s, key_el));
            } else {
                form = form.child(muted_note(
                    &s,
                    crate::i18n::t("本地 Ollama 无需 API Key，也不校验密钥"),
                ));
            }
            // 并发路数 1–8 步进器。
            let conc = settings.concurrency() as u8;
            let stepper = h_flex()
                .items_center()
                .gap(px(2.))
                .h(px(CONTROL_H))
                .child(step_button(&s, "set:tr:conc-dec", "−").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        let next = this.settings.translation.concurrency().saturating_sub(1).max(1) as u8;
                        this.update_translation_settings(|t| t.ai_concurrency = next, cx);
                    },
                )))
                .child(
                    div()
                        .w(px(32.))
                        .flex()
                        .justify_center()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(format!("{conc}")),
                )
                .child(step_button(&s, "set:tr:conc-inc", "+").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        let next = (this.settings.translation.concurrency() + 1).min(8) as u8;
                        this.update_translation_settings(|t| t.ai_concurrency = next, cx);
                    },
                )));
            let test_row = self.test_connection_row(&s, configured, cx);
            form = form
                .child(field_line(
                    crate::i18n::t("并发路数"),
                    &s,
                    h_flex().gap(px(9.)).items_center().child(stepper).child(
                        div()
                            .text_size(px(11.5))
                            .text_color(s.text3)
                            .child(crate::i18n::t("视口优先分批并发，建议 4")),
                    ),
                ))
                .child(muted_note(
                    &s,
                    crate::i18n::t("仅使用你填写的接口与密钥；关闭思考模式，默认推荐极速非思考模型"),
                ))
                .child(test_row);
            engine_rows.push(form);
        }

        let engines = section(crate::i18n::t("默认翻译引擎"), &s, engine_rows);

        let prefs = self.render_translation_prefs(cx);

        v_flex()
            .gap(px(SECTION_GAP))
            .child(engines)
            .child(prefs)
    }
}

impl AppView {
    /// 翻译设置页输入框是否正在 IME 组字。
    pub(super) fn translation_inputs_composing(&self, cx: &App) -> bool {
        [
            self.translation.deepl_key_input.as_ref(),
            self.translation.ai_key_input.as_ref(),
            self.translation.ai_base_input.as_ref(),
            self.translation.ai_model_input.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|input| input.read(cx).is_composing())
    }

    /// Esc 优先收口翻译页二次确认与下拉；返回是否已消费。
    pub(super) fn handle_translation_settings_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.translation.cache_confirm {
            self.translation.cache_confirm = false;
            cx.notify();
            return true;
        }
        if self.translation.lang_dropdown_open
            || self.translation.preset_dropdown_open
            || self.translation.transient_channel_open
        {
            self.translation.lang_dropdown_open = false;
            self.translation.preset_dropdown_open = false;
            self.translation.transient_channel_open = false;
            cx.notify();
            return true;
        }
        false
    }

    /// 点设置弹窗外/其他区域：先收起翻译页下拉与二次确认；返回是否已消费。
    pub(super) fn dismiss_translation_settings_overlays(&mut self) -> bool {
        if self.translation.lang_dropdown_open
            || self.translation.preset_dropdown_open
            || self.translation.transient_channel_open
        {
            self.translation.lang_dropdown_open = false;
            self.translation.preset_dropdown_open = false;
            self.translation.transient_channel_open = false;
            return true;
        }
        if self.translation.cache_confirm {
            self.translation.cache_confirm = false;
            return true;
        }
        false
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/deepl_api_key_link_tests.rs"]
mod deepl_api_key_link_tests;
