//! 单行极清悬浮工具条：新建与点击已有标注共用同一条胶囊。
//!
//! 对齐样例 `.floatingMark`：高亮 / 下划线 2 样式 · 8 色圆点 · 写批注。
//! 复制 / 定位 / 删除保留在右侧标注卡与标注面板上，不再重复塞进浮条。

use fullfold_core::highlight::HighlightStyle;

use crate::palette::Palette;

use super::*;

/// 胶囊宽度（对齐样例浮条：2 图标 + 8 色点 + 写批注）。
const PILL_W: f32 = 288.0;
const PILL_H: f32 = 34.0;
/// 样例浮条只提供高亮 / 下划线两种样式；旧数据里的波浪样式仍照常读取渲染。
const TOOLBAR_STYLES: [HighlightStyle; 2] = [HighlightStyle::Highlight, HighlightStyle::Underline];

impl AppView {
    /// 窗口根层单行浮条。返回 `None` 表示没有选区、也没有激活的已有标注。
    pub(crate) fn render_annotation_toolbar(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.space != crate::AppSpace::Clips
            || self.quiet_integration.quiet_dialog.is_some()
            || self.modal.dialog.is_some()
            || self.window_controls.settings_tab.is_some()
            || self.welcome.is_some()
        {
            return None;
        }
        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode != ReaderViewMode::Clean {
            return None;
        }
        let pending = clip.pending_sel.clone();
        let edit_id = clip
            .active_hl_id
            .clone()
            .filter(|_| clip.active_hl_pill_open);
        if pending.is_none() && edit_id.is_none() {
            return None;
        }
        let views = annotation_views(clip);
        let edit_view = edit_id
            .as_ref()
            .and_then(|id| views.iter().find(|view| &view.id == id))
            .cloned();
        if edit_id.is_some() && edit_view.is_none() {
            return None;
        }
        let active_color = edit_view
            .as_ref()
            .map(|view| view.color.clone())
            .unwrap_or_else(|| clip.active_hl_color.clone());
        let active_style = edit_view
            .as_ref()
            .map(|view| view.style)
            .unwrap_or(clip.active_hl_style);
        let note = edit_view
            .as_ref()
            .map(|view| view.note.clone())
            .unwrap_or_default();
        let tv = clip.tv_state.clone();
        let display_range = edit_view.as_ref().and_then(|view| view.display.clone());
        let reader_left = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0) + self.collection.content_w
        };
        let fallback_x = reader_left + ((self.viewport_w - reader_left) * 0.5).max(120.0);
        let fallback = point(px(fallback_x), px(150.0));
        let anchor = if pending.is_some() {
            clip.sel_popover_pos
                .unwrap_or_else(|| point(px(fallback_x), px(150.0)))
        } else if let Some(stored) = clip.active_hl_pill_anchor {
            stored
        } else {
            popover_anchor_point(tv.as_ref(), display_range.as_ref(), fallback, cx)
        };
        let view = crate::overlay_pos::Rect::new(
            reader_left,
            52.0,
            (self.viewport_w - reader_left).max(1.0),
            (self.viewport_h - 52.0 - 72.0).max(90.0),
        );
        let placed = crate::overlay_pos::place(
            crate::overlay_pos::Rect::new(anchor.x.as_f32(), anchor.y.as_f32(), 0.0, 20.0),
            (PILL_W, PILL_H),
            view,
            crate::overlay_pos::Side::Top,
        );

        let mut pill = h_flex()
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y))
            .h(px(PILL_H))
            .w(px(PILL_W))
            .px(px(3.))
            .gap(px(3.))
            .rounded(px(crate::palette::RADIUS_TROUGH))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());

        for style in TOOLBAR_STYLES {
            let active = active_style == style;
            let color_key = active_color.clone();
            let pending_sel = pending.clone();
            let edit_hl = edit_id.clone();
            let icon = match style {
                HighlightStyle::Underline => IconName::Underline,
                _ => IconName::Highlighter,
            };
            pill = pill.child(
                div()
                    .id(format!("anno:style:{}", style.as_str()))
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(palette::control_bg(&p, active, false))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(icon, 15., if active { p.text } else { p.text_secondary }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let color = color_key.clone();
                            match (&edit_hl, &pending_sel) {
                                (Some(id), _) => this.update_highlight_style(id, style, cx),
                                (None, Some(sel)) => this.create_highlight_from_pending(
                                    sel.clone(),
                                    &color,
                                    style,
                                    false,
                                    window,
                                    cx,
                                ),
                                _ => {}
                            }
                        }),
                    ),
            );
        }

        pill = pill.child(
            div()
                .w(px(1.))
                .h(px(15.))
                .rounded(px(1.))
                .bg(p.divider)
                .mx(px(2.)),
        );

        let mut dots = h_flex().gap(px(4.)).items_center().px(px(2.));
        for spec in palette::colors() {
            let active = active_color == spec.key;
            let color_key = spec.key;
            let pending_sel = pending.clone();
            let edit_hl = edit_id.clone();
            let mut dot = div()
                .id(format!("anno:color:{color_key}"))
                .w(px(14.))
                .h(px(14.))
                .rounded(px(7.))
                .bg(palette::dot(color_key))
                .cursor_pointer()
                .hover(|s| s.opacity(0.86));
            if active {
                dot = dot.border_2().border_color(p.text);
            }
            dots = dots.child(dot.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    match (&edit_hl, &pending_sel) {
                        (Some(id), _) => this.update_highlight_color(id, color_key, cx),
                        (None, Some(sel)) => this.create_highlight_from_pending(
                            sel.clone(),
                            color_key,
                            active_style,
                            false,
                            window,
                            cx,
                        ),
                        _ => {}
                    }
                }),
            ));
        }
        pill = pill.child(dots);
        pill = pill.child(
            div()
                .w(px(1.))
                .h(px(15.))
                .rounded(px(1.))
                .bg(p.divider)
                .mx(px(2.)),
        );

        // 写批注：创建选择立即落库并打开批注输入；已有标注则直接进入编辑。
        let pending_note = pending;
        let edit_note = edit_id;
        let current_color = active_color;
        let current_style = active_style;
        let note_for_edit = note;
        pill = pill.child(
            text_action("anno:note", crate::i18n::t("写批注"), &p, false).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    match (&edit_note, &pending_note) {
                        (Some(id), _) => {
                            let id = id.clone();
                            let note = note_for_edit.clone();
                            this.begin_annotation_note_edit(&id, note, window, cx);
                        }
                        (None, Some(sel)) => this.create_highlight_from_pending(
                            sel.clone(),
                            &current_color,
                            current_style,
                            true,
                            window,
                            cx,
                        ),
                        _ => {}
                    }
                }),
            ),
        );

        Some(pill)
    }
}

fn text_action(key: &str, label: &str, p: &Palette, danger: bool) -> Stateful<Div> {
    let ink = if danger { p.danger } else { p.text_secondary };
    let hover_ink = if danger { p.danger } else { p.text };
    div()
        .id(key.to_string())
        .h(px(26.))
        .px(px(7.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink)
        .hover(|s| s.bg(p.hover).text_color(hover_ink))
        .child(label.to_string())
}
