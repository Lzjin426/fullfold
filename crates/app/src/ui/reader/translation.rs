//! 阅读器顶栏「译」入口与严格锚定下拉菜单。
//!
//! 入口位于字号 `T` 与「标注 (N)」之间：未翻译时是克制的 `languages` 线性图标，
//! 翻译后呈柔和浅蓝激活胶囊；菜单锚定触发按钮真实矩形，支持 Esc 关闭与还焦。

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use fullfold_core::translate::{AiPreset, ArticleBlock, EngineKind, TranslationMode};
use gpui_kit::component::text::markdown_ast;

use crate::palette::{alpha_mul, RADIUS_CARD, RADIUS_CONTROL};
use crate::ui::widgets::*;
use crate::AppView;

use super::header_layout::ReaderHeaderPlan;

/// 激活态胶囊宽度：与「标注 (N)」胶囊同源的文本测量 + 相同的内边距/图标/箭头常量。
pub(crate) fn translate_pill_width(label: &str) -> f32 {
    // 与渲染层一致：左右 padding 8×2 + 图标 14 + 间距 4 + 文案 + 间距 4 + 箭头 10。
    2.0 * 8.0 + 14.0 + 4.0 + super::header_layout::pill_text_width(label, 12.0) + 4.0 + 10.0
}

/// 按展示列表 item 区间求视口覆盖的原文块 ID：
/// 展示 Markdown 顶层节点（与 TextView 虚拟列表 item 一一对应）→ 展示字节区间 →
/// IndentMap 映回原文偏移 → 与 ArticleBlock.start/end 求交。
pub(crate) fn visible_block_ids_for_item_range(
    blocks: &[ArticleBlock],
    display_markdown: &str,
    indent_map: &super::logic::IndentMap,
    item_range: std::ops::Range<usize>,
) -> Vec<String> {
    if item_range.start >= item_range.end {
        return Vec::new();
    }
    let Ok(doc) = markdown::to_mdast(display_markdown, &markdown::ParseOptions::default())
    else {
        return Vec::new();
    };
    let markdown_ast::Node::Root(root) = doc else {
        return Vec::new();
    };
    let len = root.children.len();
    if len == 0 || item_range.start >= len {
        return Vec::new();
    }
    let first = item_range.start;
    let last = item_range.end.saturating_sub(1).min(len - 1);
    let (Some(start_pos), Some(end_pos)) = (
        root.children[first].position(),
        root.children[last].position(),
    ) else {
        return Vec::new();
    };
    let display_range = start_pos.start.offset..end_pos.end.offset;
    let source_range = indent_map.to_source(display_range);
    if source_range.start >= source_range.end {
        return Vec::new();
    }
    blocks
        .iter()
        .filter(|b| b.translatable && b.start < source_range.end && b.end > source_range.start)
        .map(|b| b.id.clone())
        .collect()
}

impl AppView {
    /// 当前翻译按钮文案（激活态胶囊）；未翻译或原文模式返回 `None`。
    pub(crate) fn translate_button_label(&self) -> Option<&'static str> {
        let tr = &self.translation.reader;
        if !tr.has_translations() || tr.mode == TranslationMode::Original {
            return None;
        }
        Some(match tr.mode {
            TranslationMode::TranslationOnly => crate::i18n::t("仅译文"),
            _ => crate::i18n::t("双语"),
        })
    }

    /// 顶栏「译」入口（阅读器顶栏右侧、字号 T 与标注之间）。
    pub(crate) fn render_reader_translate_button(
        &mut self,
        plan: &ReaderHeaderPlan,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let label = self.translate_button_label();
        let active = label.is_some() || self.translation.reader.menu_open;
        let busy = self.translation.reader.status.is_busy();
        let hover = self.hover_value("rp:translate");
        let tip = crate::i18n::t("全文翻译");
        let fg = if label.is_some() || self.translation.reader.menu_open {
            p.accent
        } else {
            p.text_secondary
        };
        let bg = if label.is_some() || self.translation.reader.menu_open {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            crate::palette::transparent()
        };
        let width = if label.is_some() {
            plan.translate_w
        } else {
            plan.btn_w
        };
        let mut btn = h_flex()
            .id("rp:translate")
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(crate::ui::metrics::TOOLBAR_PILL_BTN_H))
            .rounded(px(RADIUS_CONTROL))
            .bg(bg)
            .items_center()
            .justify_center()
            .gap(px(4.))
            .cursor_pointer()
            .child(icon_el(IconName::Languages, 14., fg));
        if let Some(label) = label {
            btn = btn
                .px(px(8.))
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(relative(1.2))
                        .text_color(fg)
                        .child(label),
                )
                .child(icon_el(IconName::ChevronDown, 10., fg));
        } else if busy {
            btn = btn.child(
                div()
                    .w(px(5.))
                    .h(px(5.))
                    .rounded_full()
                    .bg(p.accent),
            );
        }
        btn = btn.child(crate::ui::shared::tile_rects::tile_rect_probe(
            &self.navigation.tile_rects,
            "rp:translate".into(),
        ));
        let _ = tip;
        btn.on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("rp:translate", if *h { 1. } else { 0. });
            if *h {
                this.tip_enter("reader-top", "rp:translate");
            } else {
                this.tip_leave("reader-top", "rp:translate");
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:translate");
                cx.notify();
            }),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.translation_toggle_menu(cx);
        }))
        .into_any_element()
    }

    /// 严格锚定触发按钮的翻译下拉菜单；`None` 表示未展开。
    pub(crate) fn render_translate_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.translation.reader.menu_open {
            return None;
        }
        if self.clip_reader.is_none() || self.space != crate::AppSpace::Clips {
            return None;
        }
        let p = self.palette;
        let s = crate::ui::settings_modal::SettingsStyle::for_palette(p.is_dark);
        let menu_w = 252.0f32;
        let vh = self.viewport_h;
        let (pane_w, _max_w, _side_pad, _compact, pane_left) = self.reader_pane_geometry();
        let btn = self
            .navigation
            .tile_rects
            .get_visible("rp:translate", self.viewport_w, vh);
        let (desired_x, desired_y) = if let Some(r) = btn {
            (r.right() - pane_left - menu_w, r.bottom() + 6.0)
        } else {
            let inset = self.navigation.reader_typo_right_inset + 40.0;
            (pane_w - inset - menu_w, 56.0)
        };
        let view = crate::overlay_pos::Rect::new(
            0.0,
            52.0,
            pane_w,
            (vh - 52.0 - 72.0).max(160.0),
        );
        let placed = crate::overlay_pos::clamp_into(
            (desired_x.max(8.0), desired_y),
            (menu_w, 388.0),
            view,
        );
        let max_h = placed.max_height.unwrap_or_else(|| {
            crate::overlay_pos::height_from(view, placed.y).max(160.0)
        });

        let tr = &self.translation.reader;
        let mode = tr.mode;
        let has_tr = tr.has_translations();
        let busy_now = tr.status.is_busy();
        let failed_count = tr.failed.len() + usize::from(tr.title_failed.is_some());
        let settings = self.settings.translation.clone();

        let mut panel = v_flex()
            .id("rp:translate-menu")
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y))
            .w(px(menu_w))
            .max_h(px(max_h))
            .overflow_y_scroll()
            .p(px(10.))
            .gap(px(8.))
            .rounded(px(RADIUS_CARD))
            .bg(p.raised)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.translation_close_menu(cx);
                this.grid_focus.focus(window, cx);
            }));
        panel = panel.border_1();
        panel = panel.border_color(p.divider);

        // 1. 三段显示模式：原文 / 双语 / 仅译文。
        let mut seg = h_flex()
            .w_full()
            .h(px(30.))
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(9.))
            .bg(s.seg_bg)
            .items_center();
        for (m, label, key) in [
            (TranslationMode::Original, crate::i18n::t("原文"), "rp:tr:mode:orig"),
            (TranslationMode::Bilingual, crate::i18n::t("双语"), "rp:tr:mode:bi"),
            (
                TranslationMode::TranslationOnly,
                crate::i18n::t("仅译文"),
                "rp:tr:mode:only",
            ),
        ] {
            let active = mode == m;
            let hover = self.hover_value(key);
            let enabled = m == TranslationMode::Original || has_tr || busy_now;
            let mut mode_btn = h_flex()
                .id(key)
                .flex_1()
                .h(px(24.))
                .rounded(px(6.))
                .justify_center()
                .items_center()
                .cursor_pointer()
                .bg(if active { s.seg_active } else { crate::palette::transparent() })
                .when(active, |d| d.shadow(s.seg_thumb_shadow.clone()))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active {
                    s.text_strong
                } else if enabled {
                    crate::palette::mix(s.text2, s.text_strong, hover)
                } else {
                    alpha_mul(s.text3, 0.7)
                })
                .child(label);
            #[cfg(feature = "devtools")]
            {
                mode_btn = mode_btn
                    .relative()
                    .child(crate::devtools::named_rect_probe(key));
            }
            seg = seg.child(
                mode_btn
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if m == TranslationMode::Original || has_tr || busy_now {
                            this.translation_set_mode(m, cx);
                        } else {
                            this.translation_start(false, cx);
                        }
                    })),
            );
        }
        panel = panel.child(seg);

        // 2. 翻译引擎快捷单选。
        panel = panel.child(
            div()
                .px(px(2.))
                .pt(px(2.))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("翻译引擎")),
        );
        let engine = settings.engine_kind();
        let ai_label = format!(
            "AI · {}",
            if settings.ai_model.trim().is_empty() {
                AiPreset::from_wire(&settings.ai_preset).label()
            } else {
                settings.ai_model.trim()
            }
        );
        for (kind, label, key) in [
            (EngineKind::Free, crate::i18n::t("免费极速机翻").to_string(), "rp:tr:eng:free"),
            (EngineKind::Deepl, crate::i18n::t("DeepL API").to_string(), "rp:tr:eng:deepl"),
            (EngineKind::Ai, ai_label, "rp:tr:eng:ai"),
        ] {
            let active = engine == kind;
            let hover = self.hover_value(key);
            let mut engine_btn = h_flex()
                .id(key)
                .w_full()
                .h(px(30.))
                .px(px(6.))
                .gap(px(8.))
                .rounded(px(7.))
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, hover))
                .child(with_hairline_border(
                    div()
                        .w(px(14.))
                        .h(px(14.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center(),
                    if active { p.accent } else { p.border },
                ).when(active, |d| {
                    d.child(div().w(px(7.)).h(px(7.)).rounded_full().bg(p.accent))
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.5))
                        .text_color(if active { p.text } else { p.text_secondary })
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label),
                );
            #[cfg(feature = "devtools")]
            {
                engine_btn = engine_btn
                    .relative()
                    .child(crate::devtools::named_rect_probe(key));
            }
            panel = panel.child(
                engine_btn
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.translation_select_engine(kind, cx);
                    })),
            );
        }

        panel = panel.child(div().w_full().h(px(1.)).bg(p.divider));

        // 3. 操作区：重新翻译 / 导出附带双语 / 管理翻译引擎。
        let retrans_hover = self.hover_value("rp:tr:retranslate");
        panel = panel.child(
            h_flex()
                .id("rp:tr:retranslate")
                .w_full()
                .h(px(30.))
                .px(px(6.))
                .gap(px(8.))
                .rounded(px(7.))
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, retrans_hover))
                .child(icon_el(IconName::RotateCw, 13., p.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .text_color(p.text)
                        .child(crate::i18n::t("重新翻译")),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:tr:retranslate", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.translation_start(true, cx);
                })),
        );
        if failed_count > 0 {
            let retry_all_hover = self.hover_value("rp:tr:retry-all");
            panel = panel.child(
                h_flex()
                    .id("rp:tr:retry-all")
                    .w_full()
                    .h(px(30.))
                    .px(px(6.))
                    .gap(px(8.))
                    .rounded(px(7.))
                    .items_center()
                    .cursor_pointer()
                    .bg(alpha_mul(p.hover, retry_all_hover))
                    .child(icon_el(IconName::RotateCw, 13., p.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .text_color(p.text)
                            .child(crate::i18n::tf(
                                "重试全部失败项（{count}）",
                                &[("count", failed_count.to_string())],
                            )),
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("rp:tr:retry-all", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.translation_retry_all_failed(cx);
                    })),
            );
        }
        let export_on = settings.export_bilingual;
        let export_hover = self.hover_value("rp:tr:export-bi");
        panel = panel.child(
            h_flex()
                .id("rp:tr:export-bi")
                .w_full()
                .h(px(30.))
                .px(px(6.))
                .gap(px(8.))
                .rounded(px(7.))
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, export_hover))
                .child(icon_el(IconName::FileText, 13., p.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .text_color(p.text)
                        .child(crate::i18n::t("导出时附带双语")),
                )
                .child(ink_toggle(p.is_dark, export_on))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:tr:export-bi", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings.translation.export_bilingual =
                        !this.settings.translation.export_bilingual;
                    this.save_preferences();
                    cx.notify();
                })),
        );
        let manage_hover = self.hover_value("rp:tr:manage");
        panel = panel.child(
            h_flex()
                .id("rp:tr:manage")
                .w_full()
                .h(px(30.))
                .px(px(6.))
                .gap(px(8.))
                .rounded(px(7.))
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, manage_hover))
                .child(icon_el(IconName::Settings, 13., p.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .text_color(p.text)
                        .child(crate::i18n::t("管理翻译引擎…")),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:tr:manage", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.translation_open_settings(cx);
                })),
        );

        Some(panel.into_any_element())
    }

    /// 文章元信息行右侧的翻译状态标注。
    pub(crate) fn translation_meta_status(&self) -> Option<String> {
        let tr = &self.translation.reader;
        if tr.clip_id.is_none() {
            return None;
        }
        match &tr.status {
            crate::state::translation::TranslationStatus::Translating { .. } => {
                let total = tr.total_batches.max(1);
                let done = tr.done_batches.min(total);
                Some(crate::i18n::tf(
                    "正在翻译 {done}/{total}",
                    &[("done", done.to_string()), ("total", total.to_string())],
                ))
            }
            crate::state::translation::TranslationStatus::LoadingCache => {
                Some(crate::i18n::t("正在读取本地译文…").to_string())
            }
            _ => {
                if let Some(err) = tr.failed.values().next() {
                    Some(crate::app::translation_helpers::friendly_translation_failure(err))
                } else if let crate::state::translation::TranslationStatus::Failed(err) = &tr.status {
                    Some(crate::app::translation_helpers::friendly_translation_failure(err))
                } else if tr.blocks.iter().any(|b| b.degraded.as_deref() == Some("html_table")) {
                    Some(crate::i18n::t("HTML 表格保持原文（暂不翻译）").to_string())
                } else if tr.has_translations() {
                    Some(crate::i18n::t("已本地缓存 · 离线秒开").to_string())
                } else {
                    None
                }
            }
        }
    }

    /// 翻译设置的诊断摘要（脱敏，不含密钥）。
    pub(crate) fn translation_diagnostic_summary(&self) -> String {
        let mut settings = self.settings.clone();
        settings.translation.normalize();
        settings.diagnostic_json(&self.translation.secrets)
    }
}
