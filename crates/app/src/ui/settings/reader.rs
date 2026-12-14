//! Settings reader.

use super::*;
use crate::ui::reader_pane::READER_FONT_PRESETS;

impl AppView {
    pub(super) fn render_settings_reader(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let fs = fullfold_core::config::typography::clamp_reader_font_size(self.settings.reader_font_size);
        let lh = fullfold_core::config::typography::clamp_reader_line_height(self.settings.reader_line_height);
        let rw = self.settings.reader_width.clone();

        let controls = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(12.))
            // 1. 字号
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("正文字号"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("调整阅读正文的基础字号（13–22）"),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                ghost_step_button(&p, "set:rd:fs-dec", "−")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_font_size =
                                            this.settings.reader_font_size.saturating_sub(1).max(fullfold_core::config::typography::READER_FONT_SIZE_MIN);
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(34.))
                                    .flex()
                                    .justify_center()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(fs.to_string()),
                            )
                            .child(
                                ghost_step_button(&p, "set:rd:fs-inc", "+")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_font_size =
                                            (this.settings.reader_font_size + 1).min(fullfold_core::config::typography::READER_FONT_SIZE_MAX);
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(sep(&p))
            // 2. 行距
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("行距"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("影响长文段落的纵向呼吸感"),
                            ),
                    )
                    .child({
                        // 无槽文字轻选：信息密集的设置行不再铺厚重灰槽。
                        let mut seg = ghost_seg().flex_shrink_0();
                        #[cfg(feature = "devtools")]
                        {
                            seg = seg.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.settings_lh_seg.clone(),
                            ));
                        }
                        for (label, val, id) in [
                            ("紧凑", 155u32, "set:rd:lh-155"),
                            ("舒适", 175u32, "set:rd:lh-175"),
                            ("宽松", 195u32, "set:rd:lh-195"),
                        ] {
                            let active = (lh as i32 - val as i32).abs() <= 10;
                            let hover = self.hover_value(id);
                            seg = seg.child(
                                ghost_seg_option(&p, id, label, active, hover)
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
                        seg
                    }),
            )
            .child(sep(&p))
            // 3. 版心宽度
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("版心宽度"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("窄 · 适中 · 宽（字号不变，单行字数会随之变化）"),
                            ),
                    )
                    .child({
                        // 无槽文字轻选：三段窄/适中/宽只留极轻文字态。
                        let mut seg = ghost_seg().flex_shrink_0();
                        #[cfg(feature = "devtools")]
                        {
                            seg = seg.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.settings_rw_seg.clone(),
                            ));
                        }
                        for (label, val, id) in [
                            ("窄", "narrow", "set:rd:w-narrow"),
                            ("适中", "medium", "set:rd:w-medium"),
                            ("宽", "wide", "set:rd:w-wide"),
                        ] {
                            let active = rw == val;
                            let hover = self.hover_value(id);
                            seg = seg.child(
                                ghost_seg_option(&p, id, label, active, hover)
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
                        seg
                    }),
            )
            .child(sep(&p))
            // 4. 字体预设（黑体 / 宋体 / 楷体 / 圆体）：与阅读器弹层同源。
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("正文字体"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("按系统已安装字体自动回退，缺字时保持默认黑体"),
                            ),
                    )
                    .child({
                        let current_font = self.settings.reader_font.clone();
                        let mut seg = ghost_seg().flex_shrink_0();
                        for (v, lbl) in READER_FONT_PRESETS.into_iter() {
                            let active = current_font == v;
                            let key = format!("set:rd:font:{v}");
                            let hover = self.hover_value(&key);
                            seg = seg.child(
                                ghost_seg_option(&p, key.clone(), lbl, active, hover)
                                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.set_reader_font(v, cx);
                                        },
                                    )),
                            );
                        }
                        seg
                    }),
            )
            .child(sep(&p))
            // 5. 首行缩进（与阅读器弹层同一持久化字段）。
            .child(
                h_flex()
                    .id("set:rd:indent")
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .cursor_pointer()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("首行缩进两字"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("中文长文阅读更接近纸质书；复制与高亮不会带出缩进空格"),
                            ),
                    )
                    .child(toggle_switch(&p, self.settings.reader_indent))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = !this.settings.reader_indent;
                        this.set_reader_indent(next, cx);
                    })),
            );

        let preview_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child("排版预览"),
            )
            .child(
                div()
                    .text_size(px(fs as f32))
                    .line_height(relative((lh as f32) / 100.0))
                    .text_color(p.text)
                    .child("本地优先的知识剪藏，把散落的网页文章、划词批注与视觉灵感沉淀到可控的本地文件夹中，随时检索并一键导入 Quiet.md。"),
            );

        v_flex().gap(px(12.)).child(controls).child(preview_card)
    }

    // ---------- Tab 4: 连接（通用「导出与连接目标」中心） ----------
}
