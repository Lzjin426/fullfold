//! Reader pane toolbar.

use super::*;
use crate::ui::metrics as m;

impl AppView {
    pub(super) fn start_bottom_tag_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("输入标签名，Enter 添加"))
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, ent, ev: &InputEvent, _, cx| {
            // Enter 与失焦都视为提交：点别处不会悄悄丢掉刚输入的标签。
            // IME 组字态的回车只确认候选；根捕获层已标记本次 Enter 属于组字，
            // 这里必须跳过 PressEnter 提交，避免标签被提前落盘。
            if matches!(ev, InputEvent::PressEnter { .. })
                && this.window_controls.ime_key_consumed.get()
            {
                return;
            }
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let raw = ent.read(cx).value().trim().to_string();
                if let Some(clip) = &mut this.clip_reader {
                    clip.tag_input = None;
                    // 底部归类栏操作的是正在展示的条目，过渡期同样不能拿 clip.id 误写新条目。
                    let target = clip.displayed_item_id().cloned();
                    if !raw.is_empty() {
                        let tags: Vec<String> = raw
                            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .collect();
                        if !tags.is_empty() {
                            if let Some(id) = target {
                                this.bg.send(Job::Patch {
                                    id,
                                    patch: Patch {
                                        add_tags: tags,
                                        ..Default::default()
                                    },
                                });
                            }
                        }
                    }
                }
                cx.notify();
            }
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.tag_input = Some((input, sub));
        }
        cx.notify();
    }

    pub fn toggle_clip_focus(&mut self, cx: &mut Context<Self>) {
        self.clip_focus_mode = !self.clip_focus_mode;
        self.collection.layout_sig = (255, 0, 0, 0, false);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub(crate) fn reader_tool_btn(
        &self,
        key: &str,
        icon: IconName,
        _tip_label: &str,
        active: bool,
        tint: Option<Hsla>,
        badge: Option<String>,
        btn_w: f32,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let bg = if active {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        let fg = tint.unwrap_or(if active { p.accent } else { p.text_secondary });
        let mut btn = div()
            .id(key.to_string())
            .relative()
            .w(px(btn_w))
            .h(px(m::TOOLBAR_PILL_BTN_H))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(icon, m::ICON_TOOLBAR, fg));
        if let Some(text) = badge {
            btn = btn.child(
                div()
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .min_w(px(12.))
                    .h(px(12.))
                    .px(px(3.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(p.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(8.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(white())
                    .child(text),
            );
        }
        btn
    }

    /// 「··· 更多」纯圆点按钮（比汉堡图标更贴近阅读顶栏语义）。
    pub(super) fn reader_dots_btn(&self, key: &str, active: bool, btn_w: f32) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let bg = if active {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        let fg = if active { p.accent } else { p.text_secondary };
        div()
            .id(key.to_string())
            .w(px(btn_w))
            .h(px(m::TOOLBAR_PILL_BTN_H))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.5))
            .cursor_pointer()
            .child(div().w(px(3.)).h(px(3.)).rounded(px(2.)).bg(fg))
            .child(div().w(px(3.)).h(px(3.)).rounded(px(2.)).bg(fg))
            .child(div().w(px(3.)).h(px(3.)).rounded(px(2.)).bg(fg))
    }
    /// 主窗顶栏左侧「专注阅读」开关（共享按钮 + 悬停提示 + 真实矩形探针）。
    pub(super) fn reader_focus_button(
        &mut self,
        focus_mode: bool,
        tip: &str,
        btn_w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.reader_tool_btn(
            "rp:focus",
            if focus_mode {
                IconName::Minimize2
            } else {
                IconName::Maximize2
            },
            tip,
            focus_mode,
            None,
            None,
            btn_w,
        )
        .relative()
        .child(crate::ui::shared::tile_rects::tile_rect_probe(
            &self.navigation.tile_rects,
            "rp:focus".into(),
        ))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("rp:focus", if *h { 1. } else { 0. });
            if *h {
                this.tip_enter("reader-top", "rp:focus");
            } else {
                this.tip_leave("reader-top", "rp:focus");
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:focus");
                cx.notify();
            }),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.toggle_clip_focus(cx);
        }))
    }

    /// 顶栏悬停气泡：只在唯一激活提示属于当前实际渲染的工具按钮时给出
    /// （文案、右缘/左缘锚点、是否左侧锚定）；偏移与布局计划同源。
    pub(super) fn reader_hover_tip(
        &self,
        tools: &[&str],
        labels: &super::header_layout::ReaderToolTips<'_>,
        plan: &super::header_layout::ReaderHeaderPlan,
        controls_avoid: f32,
        suppress_downward: bool,
        typo_open: bool,
    ) -> Option<(String, f32, bool, f32)> {
        if !crate::snapshot_webview::should_render_reader_hover_tip(
            suppress_downward,
            typo_open,
            self.navigation.popup.is_some(),
        ) {
            return None;
        }
        let active_tip = self.active_tip();
        if active_tip.is("rp:focus") {
            return Some((
                labels.focus.to_string(),
                plan.pad_l,
                true,
                plan.slot_width("rp:focus"),
            ));
        }
        let open_key = active_tip.id()?;
        if !tools.iter().any(|key| *key == open_key) {
            return None;
        }
        let text = match open_key {
            "rp:find" => labels.find,
            "rp:typo" => labels.typo,
            "rp:translate" => labels.translate,
            "rp:annotations" => labels.annotations,
            "rp:archive" => labels.archive,
            "rp:inspector" => labels.inspector,
            "popout:pin" => labels.pin,
            "popout:close" => labels.close,
            _ => labels.more,
        };
        Some((
            text.to_string(),
            plan.tooltip_offset(tools, open_key, controls_avoid),
            false,
            plan.slot_width(open_key),
        ))
    }

}
