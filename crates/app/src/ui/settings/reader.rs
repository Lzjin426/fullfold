//! 设置 → 阅读器：真实预览卡 + 排版（字号/字体/行距/版心）+ 阅读偏好（默认模式/标注/插图说明/缩进/恢复默认）。

use super::rows::*;
use super::*;
use crate::ui::reader_pane::READER_FONT_PRESETS;

impl AppView {
    pub(super) fn render_settings_reader(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let fs =
            fullfold_core::config::typography::clamp_reader_font_size(self.settings.reader_font_size);
        let lh = fullfold_core::config::typography::clamp_reader_line_height(
            self.settings.reader_line_height,
        );
        let rw = self.settings.reader_width.clone();
        let current_font = self.settings.reader_font.clone();
        let show_annotations = self.settings.reader_show_annotations;
        let show_captions = self.settings.reader_show_captions;
        let default_snapshot = self.settings.reader_default_mode == "snapshot";

        // 1. 正文字号步进器（− 取值 px +）
        let stepper = h_flex()
            .flex_shrink_0()
            .h(px(CONTROL_H))
            .items_center()
            .gap(px(2.))
            .child(
                step_button(&s, "set:rd:fs-dec", "−").on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = (this.settings.reader_font_size.saturating_sub(1))
                            .max(fullfold_core::config::typography::READER_FONT_SIZE_MIN);
                        this.set_reader_font_size_value(next, cx);
                    }),
                ),
            )
            .child(
                div()
                    .min_w(px(48.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(format!("{fs} px")),
            )
            .child(
                step_button(&s, "set:rd:fs-inc", "+").on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = (this.settings.reader_font_size + 1)
                            .min(fullfold_core::config::typography::READER_FONT_SIZE_MAX);
                        this.set_reader_font_size_value(next, cx);
                    }),
                ),
            );

        // 2. 字体（与阅读器排版弹层同源，保留全部预设含圆体）
        let mut font_seg = neutral_seg(&s);
        for (v, lbl) in READER_FONT_PRESETS.into_iter() {
            let active = current_font == v;
            let key = format!("set:rd:font:{v}");
            let hover = self.hover_value(&key);
            font_seg = font_seg.child(
                neutral_seg_option(&s, key.clone(), crate::i18n::t(lbl), active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_reader_font(v, cx);
                    })),
            );
        }

        // 3. 行距（中性分段）
        let mut lh_seg = neutral_seg(&s);
        #[cfg(feature = "devtools")]
        {
            lh_seg = lh_seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_lh_seg.clone(),
            ));
        }
        for (label, val, id) in [
            (crate::i18n::t("紧凑"), 155u32, "set:rd:lh-155"),
            (crate::i18n::t("舒适"), 175u32, "set:rd:lh-175"),
            (crate::i18n::t("宽松"), 195u32, "set:rd:lh-195"),
        ] {
            let active = (lh as i32 - val as i32).abs() <= 10;
            let hover = self.hover_value(id);
            lh_seg = lh_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.settings.reader_line_height = val;
                        this.save_preferences();
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    })),
            );
        }

        // 4. 版心宽度
        let mut rw_seg = neutral_seg(&s);
        #[cfg(feature = "devtools")]
        {
            rw_seg = rw_seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.settings_rw_seg.clone(),
            ));
        }
        for (label, val, id) in [
            (crate::i18n::t("窄"), "narrow", "set:rd:w-narrow"),
            (crate::i18n::t("适中"), "medium", "set:rd:w-medium"),
            (crate::i18n::t("宽"), "wide", "set:rd:w-wide"),
        ] {
            let active = rw == val;
            let hover = self.hover_value(id);
            rw_seg = rw_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.settings.reader_width = val.to_string();
                        this.save_preferences();
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    })),
            );
        }

        let typography = section(
            crate::i18n::t("排版"),
            &s,
            vec![
                setting_row(&s, crate::i18n::t("字号"), None, stepper),
                setting_row(&s, crate::i18n::t("字体"), None, font_seg),
                setting_row(&s, crate::i18n::t("行距"), None, lh_seg),
                setting_row(&s, crate::i18n::t("版心宽度"), None, rw_seg),
            ],
        );

        // 5. 阅读偏好
        let mut mode_seg = neutral_seg(&s);
        for (label, snapshot, id) in [
            (crate::i18n::t("纯净阅读"), false, "set:rd:mode-clean"),
            (crate::i18n::t("网页快照"), true, "set:rd:mode-snapshot"),
        ] {
            let active = default_snapshot == snapshot;
            let hover = self.hover_value(id);
            mode_seg = mode_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.settings.reader_default_mode = if snapshot {
                            "snapshot".to_string()
                        } else {
                            "clean".to_string()
                        };
                        this.save_preferences();
                        cx.notify();
                    })),
            );
        }

        let annotations_row = setting_row_clickable(
            &s,
            "set:rd:annotations",
            crate::i18n::t("显示标注"),
            Some(crate::i18n::t("关闭后正文标注与边注暂不显示，数据仍保留").to_string()),
            ink_switch(&s, show_annotations),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.settings.reader_show_annotations = !this.settings.reader_show_annotations;
            this.save_preferences();
            this.sync_clip_highlights(cx);
            cx.notify();
        }));

        let captions_row = setting_row_clickable(
            &s,
            "set:rd:captions",
            crate::i18n::t("显示插图说明"),
            Some(crate::i18n::t("在正文图片下方显示标题与来源说明").to_string()),
            ink_switch(&s, show_captions),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.settings.reader_show_captions = !this.settings.reader_show_captions;
            this.save_preferences();
            if this.clip_reader.as_ref().is_some_and(|c| c.tv_state.is_some()) {
                this.rebuild_clip_text_view(cx);
            }
            cx.notify();
        }));

        let indent_row = setting_row_clickable(
            &s,
            "set:rd:indent",
            crate::i18n::t("首行缩进两字"),
            Some(crate::i18n::t("仅影响阅读排版，复制不带空格").to_string()),
            ink_switch(&s, self.settings.reader_indent),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let next = !this.settings.reader_indent;
            this.set_reader_indent(next, cx);
        }));

        let reset_hover = self.hover_value("set:rd:reset");
        let reset_btn = small_button(
            &s,
            "set:rd:reset",
            crate::i18n::t("恢复默认"),
            reset_hover,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:rd:reset", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.reset_reader_typography(cx);
            this.show_notice(crate::i18n::t("已恢复默认阅读排版").into());
            cx.notify();
        }));

        let prefs = section(
            crate::i18n::t("阅读偏好"),
            &s,
            vec![
                setting_row(&s, crate::i18n::t("默认模式"), None, mode_seg),
                div().child(annotations_row),
                div().child(captions_row),
                div().child(indent_row),
                setting_row(&s, crate::i18n::t("阅读排版"), None, reset_btn),
            ],
        );

        // 预览卡片置顶：白卡片随当前字号 / 行距 / 版心 / 字体 / 标注 / 插图说明实时变化。
        let preview_family: Option<&'static str> = if current_font == "system" {
            None
        } else {
            crate::platform::caps::reader_font_candidates(&current_font)
                .first()
                .copied()
        };
        let body_w = match rw.as_str() {
            "narrow" => 300.0,
            "wide" => 460.0,
            _ => 380.0,
        };
        let seg = |text: &str, hl: bool| {
            let mut d = div()
                .text_size(px(fs as f32))
                .line_height(relative((lh as f32) / 100.0))
                .text_color(s.text)
                .child(text.to_string());
            if let Some(family) = preview_family {
                d = d.font_family(family);
            }
            if hl {
                d = d
                    .rounded(px(2.))
                    .bg(crate::palette::alpha_mul(
                        hsla(48. / 360., 0.95, 0.55, 1.0),
                        0.32,
                    ));
            }
            d
        };
        let body = h_flex()
            .flex_wrap()
            .items_start()
            .max_w(px(body_w))
            .child(seg(crate::i18n::t("我沿着旋梯慢慢往上走。"), false))
            .child(seg(
                crate::i18n::t("光线穿过天窗，在木质扶手上留下一条细细的亮边。"),
                show_annotations,
            ))
            .child(seg(crate::i18n::t("再往前一步，亮边就消失了。"), false));
        let mut preview_left = v_flex().flex_1().min_w(px(0.)).gap(px(8.)).child(
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(s.text_strong)
                .child(crate::i18n::t("光线落在扶手上")),
        );
        preview_left = preview_left.child(div().max_w(px(body_w)).child(body));
        if show_captions {
            preview_left = preview_left.child(
                div()
                    .text_size(px(11.))
                    .text_color(s.text3)
                    .child(crate::i18n::t("图 · 木质旋梯")),
            );
        }
        let preview = h_flex()
            .mx(px(1.))
            .mb(px(-4.))
            .px(px(23.))
            .py(px(19.))
            .gap(px(18.))
            .items_start()
            .rounded(px(12.))
            .bg(s.group_bg)
            .shadow(s.group_shadow.clone())
            .child(preview_left)
            .child(
                div()
                    .w(px(96.))
                    .h(px(66.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(gpui_kit::linear_gradient(
                        135.0,
                        gpui_kit::linear_color_stop(hsla(205. / 360., 0.62, 0.72, 1.0), 0.0),
                        gpui_kit::linear_color_stop(hsla(22. / 360., 0.58, 0.58, 1.0), 1.0),
                    ))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::Image, 20., hsla(0., 0., 1., 0.82))),
            );

        v_flex()
            .gap(px(SECTION_GAP))
            .child(preview)
            .child(typography)
            .child(prefs)
    }

    fn set_reader_font_size_value(&mut self, next: u32, cx: &mut Context<Self>) {
        let clamped =
            fullfold_core::config::typography::clamp_reader_font_size(next);
        if self.settings.reader_font_size == clamped {
            return;
        }
        self.settings.reader_font_size = clamped;
        self.save_preferences();
        cx.notify();
    }
}
