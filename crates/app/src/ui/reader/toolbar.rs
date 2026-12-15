//! Reader pane toolbar.

use super::*;

impl AppView {
    pub(super) fn start_bottom_tag_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("输入标签名，Enter 添加")));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, ent, ev: &InputEvent, _, cx| {
            // Enter 与失焦都视为提交：点别处不会悄悄丢掉刚输入的标签。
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

    pub(super) fn reader_tool_btn(
        &self,
        key: &str,
        icon: IconName,
        _tip_label: &str,
        active: bool,
        tint: Option<Hsla>,
        badge: Option<String>,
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
            .w(px(30.))
            .h(px(28.))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(icon, 15., fg));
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

    /// 阅读器顶栏小图钉：与图库/剪藏顶栏共用同一偏好与原生窗口层级路径。
    /// 网页演示（wasm）下不渲染。
    #[cfg(not(target_family = "wasm"))]
    pub(super) fn reader_pin_btn(
        &self,
        tip: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.reader_tool_btn("rp:pin", IconName::Pin, tip, on, None, None)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:pin", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:pin");
                } else {
                    this.tip_leave("reader-top", "rp:pin");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:pin");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_always_on_top(window, cx);
            }))
    }

    /// 「··· 更多」纯圆点按钮（比汉堡图标更贴近阅读顶栏语义）。
    pub(super) fn reader_dots_btn(&self, key: &str, active: bool) -> Stateful<Div> {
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
            .w(px(30.))
            .h(px(28.))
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
}
