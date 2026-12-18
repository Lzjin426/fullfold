//! Settings reader.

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

        // 1. 正文字号步进器
        let stepper = h_flex()
            .flex_shrink_0()
            .h(px(CONTROL_H))
            .items_center()
            .gap(px(2.))
            .child(
                step_button(&s, "set:rd:fs-dec", "−").on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.reader_font_size = this
                            .settings
                            .reader_font_size
                            .saturating_sub(1)
                            .max(fullfold_core::config::typography::READER_FONT_SIZE_MIN);
                        this.save_preferences();
                        cx.notify();
                    }),
                ),
            )
            .child(
                div()
                    .w(px(30.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(fs.to_string()),
            )
            .child(
                step_button(&s, "set:rd:fs-inc", "+").on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.reader_font_size = (this.settings.reader_font_size + 1)
                            .min(fullfold_core::config::typography::READER_FONT_SIZE_MAX);
                        this.save_preferences();
                        cx.notify();
                    }),
                ),
            );

        // 2. 行距（中性分段）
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

        // 3. 版心宽度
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

        // 4. 正文字体（与阅读器弹层同源）
        let current_font = self.settings.reader_font.clone();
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

        // 5. 首行缩进两字（与阅读器弹层同一持久化字段）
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

        let typography = section(
            crate::i18n::t("排版"),
            &s,
            vec![
                setting_row(&s, crate::i18n::t("正文字号"), None, stepper),
                setting_row(&s, crate::i18n::t("行距"), None, lh_seg),
                setting_row(&s, crate::i18n::t("版心宽度"), None, rw_seg),
                setting_row(&s, crate::i18n::t("正文字体"), None, font_seg),
                div().child(indent_row),
            ],
        );

        // 预览卡片跟随设计稿置顶：白卡片 + 圆角微浮，直接体现当前字号 / 行距 / 字体设置。
        let preview = v_flex()
            .mx(px(1.))
            .mb(px(-4.))
            .px(px(23.))
            .py(px(19.))
            .rounded(px(12.))
            .bg(s.group_bg)
            .shadow(s.group_shadow.clone())
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(crate::i18n::t("阅读预览")),
            )
            .child(
                div()
                    .text_size(px(fs as f32))
                    .line_height(relative((lh as f32) / 100.0))
                    .text_color(s.text)
                    .child(crate::i18n::t("本地优先的知识剪藏，把散落的网页文章、划词批注与视觉灵感沉淀到可控的本地文件夹中，随时检索并离线重读。")),
            );

        v_flex().gap(px(SECTION_GAP)).child(preview).child(typography)
    }
}
