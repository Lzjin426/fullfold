//! Reader pane selection video.

use super::*;

impl AppView {
    /// 窗口根层悬浮划词标注条（Cubox 风格双层紧凑胶囊：上层 5 色点 + 下层高亮/批注/复制，零页面抖动）。
    pub fn render_selection_popover(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.space != crate::AppSpace::Clips {
            return None;
        }
        if self.quiet_integration.quiet_dialog.is_some()
            || self.modal.dialog.is_some()
            || self.window_controls.settings_tab.is_some()
            || self.welcome.is_some()
        {
            return None;
        }
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode == ReaderViewMode::Snapshot {
            return None;
        }
        let sel_snap = clip.pending_sel.clone()?;
        let active_color = clip.active_hl_color.clone();
        let active_dot = highlight_dot_hsla(&active_color);
        let p = self.palette;

        let pop_w = 176.0f32;
        let pop_h = 78.0f32;
        let sb = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.collection.content_w
        };
        let reader_left = sb + feed;
        let fallback_x = reader_left + ((self.viewport_w - reader_left) * 0.5).max(120.0);
        let anchor = clip
            .sel_popover_pos
            .unwrap_or_else(|| point(px(fallback_x), px(150.0)));

        // 026：优先放在选区上方，放不下自动翻到下方，并避开阅读顶栏与底部快捷栏。
        let view = crate::overlay_pos::Rect::new(
            reader_left,
            52.0,
            (self.viewport_w - reader_left).max(1.0),
            (self.viewport_h - 52.0 - 72.0).max(90.0),
        );
        let placed = crate::overlay_pos::place(
            crate::overlay_pos::Rect::new(anchor.x.as_f32(), anchor.y.as_f32(), 0.0, 20.0),
            (pop_w, pop_h),
            view,
            crate::overlay_pos::Side::Top,
        );
        let left = placed.x;
        let top = placed.y;

        let sel_hl = sel_snap.clone();
        let sel_note = sel_snap.clone();
        let active_for_hl = active_color.clone();
        let active_for_note = active_color.clone();
        let quote_copy = sel_snap.quote.clone();

        // 上层：5 色圆点胶囊
        let color_pill = h_flex()
            .h(px(34.))
            .px(px(10.))
            .gap(px(9.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .children(HL_COLORS.iter().map(|(key, _label, hex)| {
                let color_key = *key;
                let is_active = active_color == color_key;
                let sel_c = sel_snap.clone();
                div()
                    .id(format!("rp:hl-pick:{color_key}"))
                    .w(px(18.))
                    .h(px(18.))
                    .rounded(px(9.))
                    .bg(rgb(*hex))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(is_active, |d| {
                        d.child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(p.raised),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_c.clone(),
                                color_key,
                                false,
                                window,
                                cx,
                            );
                        }),
                    )
            }));

        // 下层：高亮 / 批注 / 复制 / 关闭 图标胶囊
        let action_pill = h_flex()
            .h(px(36.))
            .px(px(6.))
            .gap(px(4.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .child(
                div()
                    .id("rp:hl-quick")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Highlighter, 15., active_dot))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_hl.clone(),
                                &active_for_hl,
                                false,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .child(
                div()
                    .id("rp:hl-note")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Pencil, 14.5, p.text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_note.clone(),
                                &active_for_note,
                                true,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(p.divider))
            .child(
                div()
                    .id("rp:hl-copy")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Copy, 14., p.text_secondary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            cx.write_to_clipboard(ClipboardItem::new_string(quote_copy.clone()));
                            if let Some(c) = &mut this.clip_reader {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                            }
                            this.show_notice(crate::i18n::t("已复制选中文本").into());
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .id("rp:hl-dismiss")
                    .w(px(28.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 13., p.text_tertiary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(c) = &mut this.clip_reader {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                                if let Some(tv) = c.tv_state.clone() {
                                    tv.update(cx, |s, cx| s.clear_selection(cx));
                                }
                            }
                            cx.notify();
                        }),
                    ),
            );

        Some(
            v_flex()
                .absolute()
                .left(px(left))
                .top(px(top))
                .gap(px(5.))
                .items_start()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(color_pill)
                .child(action_pill),
        )
    }
}
