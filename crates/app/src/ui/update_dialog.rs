//! 更新结果模态弹窗：失败 / 发现新版本 / 已就绪 / 待手动安装 / 安装失败统一组件。
//!
//! 复用 `modal_shell` 遮罩与居中、`SettingsStyle` 令牌、`button_shell` 共享按钮、
//! `update_badge` 20px 更新线稿圆徽；不新建私有样式或复制遮罩。

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{
    RADIUS_CARD, RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_TROUGH, alpha_mul, mix,
};
use crate::ui::settings_modal::{SettingsButtonKind, SettingsStyle, button_shell};
use crate::ui::shared::modal_shell;
use crate::ui::update_badge::update_dialog_disc;
use crate::ui::widgets::{icon_el, with_hairline_border, with_hairline_border_stateful};
use crate::update::{
    ReleaseNoteBlock, ReleaseNoteSpan, UpdateDialogAction, UpdateDialogKeyCommand,
    UpdateDialogModel, update_dialog_key_command,
};
use crate::state::update::UpdateDialogFocus as FocusSlot;
use crate::AppView;

/// 弹窗宽度：落在 420–440 建议区间，并受最小 1040×660 窗口与窄窗口约束。
pub(crate) const UPDATE_DIALOG_W: f32 = 432.0;
/// 更新说明滚动区最大高度：长 Release Notes 在正文内部滚动，不撑破弹窗。
pub(crate) const UPDATE_NOTES_MAX_H: f32 = 250.0;

const KEY_CLOSE: &str = "update:dialog:close";
const KEY_CANCEL: &str = "update:dialog:cancel";
const KEY_PRIMARY: &str = "update:dialog:primary";

gpui_kit::actions!(
    update_dialog_keys,
    [
        UpdateDialogTab,
        UpdateDialogTabPrev,
        UpdateDialogActivate,
        UpdateDialogClose
    ]
);

/// 模态层按键绑定：在 `UpdateDialog` key context 下覆盖 Root 的 Tab 焦点遍历，
/// 确保 Tab / Shift+Tab / Enter / Space / Esc 都只在本层两按钮间流转。
pub(crate) fn install_key_bindings(cx: &mut gpui_kit::App) {
    cx.bind_keys([
        gpui_kit::KeyBinding::new("tab", UpdateDialogTab, Some("UpdateDialog")),
        gpui_kit::KeyBinding::new("shift-tab", UpdateDialogTabPrev, Some("UpdateDialog")),
        gpui_kit::KeyBinding::new("enter", UpdateDialogActivate, Some("UpdateDialog")),
        gpui_kit::KeyBinding::new("space", UpdateDialogActivate, Some("UpdateDialog")),
        gpui_kit::KeyBinding::new("escape", UpdateDialogClose, Some("UpdateDialog")),
    ]);
}

impl AppView {
    /// 打开更新结果弹窗（默认聚焦安全的「稍后」，下一帧由渲染层把焦点移入弹窗容器）。
    pub(crate) fn open_update_dialog(
        &mut self,
        model: UpdateDialogModel,
        cx: &mut Context<Self>,
    ) {
        self.updates.open_update_dialog(model);
        #[cfg(feature = "devtools")]
        {
            self.updates.dev_return_focus_restored = false;
            self.updates.dev_restore_target = None;
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 关闭更新结果弹窗：只关这一层并恢复打开前焦点，页面/选区/滚动/搜索/设置页签不动。
    pub(crate) fn close_update_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.close_update_dialog() {
            self.restore_update_dialog_focus(window, cx);
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            cx.notify();
        }
    }

    /// 无 Window 的关闭路径（如新一轮菜单检查把旧结果替换为轻提示）：下一帧补还焦点。
    pub(crate) fn close_update_dialog_without_window(&mut self) {
        if self.updates.close_update_dialog() {
            self.updates.update_dialog_refocus_pending = true;
        }
    }

    fn restore_update_dialog_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.updates.update_dialog_focus_pending = false;
        self.updates.update_dialog_refocus_pending = false;
        let target = self
            .updates
            .update_dialog_return_focus
            .take()
            .unwrap_or_else(|| self.grid_focus.clone());
        #[cfg(feature = "devtools")]
        {
            self.updates.dev_restore_target = Some(target.clone());
            self.updates.dev_return_focus_restored = false;
        }
        target.focus(window, cx);
    }

    /// 弹窗打开时下一帧抓焦（并记录打开前的焦点句柄用于关闭归还）。
    pub(crate) fn sync_update_dialog_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "devtools")]
        {
            self.updates.dev_dialog_focused = self.updates.update_dialog.is_some()
                && window
                    .focused(cx)
                    .is_some_and(|handle| handle == self.update_dialog_focus);
            if self.updates.update_dialog.is_none() {
                if let Some(target) = self.updates.dev_restore_target.clone() {
                    if window.focused(cx).is_some_and(|handle| handle == target) {
                        self.updates.dev_return_focus_restored = true;
                        self.updates.dev_restore_target = None;
                        self.dev_dirty = true;
                    }
                }
            }
        }
        if self.updates.update_dialog_focus_pending && self.updates.update_dialog.is_some() {
            self.updates.update_dialog_focus_pending = false;
            let previous = window.focused(cx);
            if let Some(dialog) = self.updates.update_dialog.as_mut() {
                if dialog.return_focus.is_none() {
                    dialog.return_focus = previous.clone();
                }
                self.updates.update_dialog_return_focus = dialog.return_focus.clone();
            }
            let target = self.update_dialog_focus.clone();
            window.on_next_frame(move |window, cx| target.focus(window, cx));
        }
        if self.updates.update_dialog_refocus_pending && self.updates.update_dialog.is_none() {
            self.restore_update_dialog_focus(window, cx);
        }
    }

    /// 弹窗内按键：默认聚焦「稍后」，Tab/方向键只在本层两按钮切换，Esc 只关本层，其余吞掉。
    pub(crate) fn handle_update_dialog_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.updates.update_dialog.is_none() {
            return;
        }
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let command = update_dialog_key_command(
            key,
            mods.shift,
            mods.control || mods.platform,
            mods.alt,
            ev.is_held,
        );
        match command {
            UpdateDialogKeyCommand::Close => self.close_update_dialog(window, cx),
            UpdateDialogKeyCommand::ToggleFocus => self.toggle_update_dialog_focus(cx),
            UpdateDialogKeyCommand::ActivateFocused => {
                let primary = self
                    .updates
                    .update_dialog
                    .as_ref()
                    .is_some_and(|d| d.focus == FocusSlot::Primary);
                if primary {
                    self.activate_update_dialog_primary(window, cx);
                } else {
                    self.close_update_dialog(window, cx);
                }
            }
            UpdateDialogKeyCommand::Swallow => {}
        }
        cx.stop_propagation();
    }

    fn toggle_update_dialog_focus(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.updates.update_dialog.as_mut() {
            dialog.focus = match dialog.focus {
                FocusSlot::Secondary => FocusSlot::Primary,
                FocusSlot::Primary => FocusSlot::Secondary,
            };
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            cx.notify();
        }
    }

    /// 主按钮动作接线：全部只在用户点击/回车确认后执行，先关弹窗再触发既有流程。
    pub(crate) fn activate_update_dialog_primary(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = self
            .updates
            .update_dialog
            .as_ref()
            .map(|dialog| dialog.model.action)
        else {
            return;
        };
        #[cfg(feature = "devtools")]
        {
            self.updates.dev_last_update_action = Some(match action {
                UpdateDialogAction::DownloadUpdate => "download_update",
                UpdateDialogAction::RetryCheck => "retry_check",
                UpdateDialogAction::RestartUpdate => "restart_update",
                UpdateDialogAction::OpenInstaller => "open_installer",
                UpdateDialogAction::RetryInstall => "retry_install",
            });
            self.dev_dirty = true;
        }
        self.close_update_dialog(window, cx);
        // devtools 动作接线验收：仅记录动作并关闭弹窗，不实际重启/拉起安装器/重装。
        #[cfg(feature = "devtools")]
        if std::env::var("FULLFOLD_UPDATE_DIALOG_DRY_RUN")
            .ok()
            .as_deref()
            == Some("1")
        {
            cx.notify();
            return;
        }
        match action {
            UpdateDialogAction::DownloadUpdate => self.download_update(cx),
            UpdateDialogAction::RetryCheck | UpdateDialogAction::RetryInstall => {
                self.retry_update_from_menu(cx);
            }
            UpdateDialogAction::RestartUpdate => self.restart_update_now(window, cx),
            UpdateDialogAction::OpenInstaller => self.open_ready_installer(cx),
        }
        cx.notify();
    }

    pub(crate) fn render_update_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (model, focus_slot, scroll) = {
            let dialog = self.updates.update_dialog.as_ref()?;
            (dialog.model.clone(), dialog.focus, dialog.scroll.clone())
        };
        let p = self.palette;
        let ms = SettingsStyle::dialog(p.is_dark);
        let close_hover = self.hover_value(KEY_CLOSE);
        let cancel_hover = self.hover_value(KEY_CANCEL);
        let primary_hover = self.hover_value(KEY_PRIMARY);
        let dialog_focus = self.update_dialog_focus.clone();

        let close_btn = div()
            .id(KEY_CLOSE)
            .flex_shrink_0()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(RADIUS_CONTROL))
            .bg(alpha_mul(ms.hover, close_hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .occlude()
            .child(icon_el(IconName::X, 15., mix(ms.text2, ms.text_strong, close_hover)))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target(KEY_CLOSE, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_update_dialog(window, cx);
            }));

        let header = h_flex()
            .items_start()
            .gap(px(12.))
            .px(px(24.))
            .pt(px(22.))
            .pb(px(14.))
            .child(
                with_hairline_border(
                    div()
                        .w(px(36.))
                        .h(px(36.))
                        .flex_shrink_0()
                        .rounded(px(RADIUS_TROUGH))
                        .bg(ms.group_bg)
                        .flex()
                        .items_center()
                        .justify_center(),
                    ms.border_soft,
                )
                .child(update_dialog_disc(&p, model.visual)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .pt(px(1.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .line_height(relative(1.32))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ms.text_strong)
                            .child(model.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(relative(1.4))
                            .text_color(ms.text2)
                            .child(model.subtitle.clone()),
                    ),
            )
            .child(close_btn);

        let mut body = v_flex().px(px(24.)).pb(px(16.)).gap(px(12.));
        if let Some(notes) = &model.notes {
            let notes_content = render_release_notes(notes, &p, &ms);
            let notes_box = with_hairline_border(
                v_flex()
                    .relative()
                    .w_full()
                    .min_w(px(0.))
                    .rounded(px(RADIUS_CARD))
                    .bg(ms.group_bg)
                    .overflow_hidden(),
                ms.border_soft,
            )
                .child(
                    div()
                        .id("update:dialog:notes")
                        .w_full()
                        .min_w(px(0.))
                        .max_h(px(UPDATE_NOTES_MAX_H))
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .child(div().px(px(14.)).py(px(12.)).child(notes_content)),
                );
            body = body.child(notes_box.vertical_scrollbar(&scroll));
        }
        if let Some(message) = &model.message {
            body = body.child(
                div()
                    .w_full()
                    .min_w(px(0.))
                    .whitespace_normal()
                    .text_size(px(12.))
                    .line_height(relative(1.55))
                    .text_color(ms.text)
                    .child(message.clone()),
            );
        }
        if let Some(hint) = &model.hint {
            body = body.child(
                div()
                    .w_full()
                    .min_w(px(0.))
                    .whitespace_normal()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(ms.text2)
                    .child(hint.clone()),
            );
        }

        let secondary_focused = focus_slot == FocusSlot::Secondary;
        let primary_focused = focus_slot == FocusSlot::Primary;

        let cancel_btn = button_shell(
            &ms,
            KEY_CANCEL,
            SettingsButtonKind::Secondary,
            cancel_hover,
            true,
        )
        .min_w(px(64.))
        .when(secondary_focused, |button| {
            button.shadow(crate::ui::shared::pill::focus_ring(p.accent))
        })
        .child(model.secondary_label.clone())
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target(KEY_CANCEL, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_update_dialog(window, cx);
        }));

        let primary_btn = button_shell(
            &ms,
            KEY_PRIMARY,
            SettingsButtonKind::Primary,
            primary_hover,
            true,
        )
        .min_w(px(88.))
        .when(primary_focused, |button| {
            button.shadow(crate::ui::shared::pill::focus_ring(p.accent))
        })
        .child(model.primary_label.clone())
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target(KEY_PRIMARY, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.activate_update_dialog_primary(window, cx);
        }));

        let footer = h_flex()
            .w_full()
            .justify_end()
            .items_center()
            .gap(px(8.))
            .px(px(24.))
            .py(px(14.))
            .border_t_1()
            .border_color(ms.divider)
            .child(cancel_btn)
            .child(primary_btn);

        let card_w = UPDATE_DIALOG_W.min((self.viewport_w - 32.0).max(320.0));
        let card = with_hairline_border_stateful(
            v_flex()
                .id("update:dialog:card")
                .w(px(card_w))
                .max_h(px((self.viewport_h - 40.0).max(240.0)))
                .rounded(px(RADIUS_DIALOG))
                .overflow_hidden()
                .bg(ms.modal_bg)
                .shadow(ms.dialog_shadow.clone()),
            ms.border_soft,
        )
            .track_focus(&dialog_focus)
            .key_context("UpdateDialog")
            .on_action(cx.listener(|this, _: &UpdateDialogTab, _, cx| {
                this.toggle_update_dialog_focus(cx);
            }))
            .on_action(cx.listener(|this, _: &UpdateDialogTabPrev, _, cx| {
                this.toggle_update_dialog_focus(cx);
            }))
            .on_action(cx.listener(|this, _: &UpdateDialogActivate, window, cx| {
                let primary = this
                    .updates
                    .update_dialog
                    .as_ref()
                    .is_some_and(|d| d.focus == FocusSlot::Primary);
                if primary {
                    this.activate_update_dialog_primary(window, cx);
                } else {
                    this.close_update_dialog(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &UpdateDialogClose, window, cx| {
                this.close_update_dialog(window, cx);
            }))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);
        #[cfg(feature = "devtools")]
        let card = card.child(crate::devtools::named_rect_probe("update:dialog:card"));

        Some(
            modal_shell::frame()
                .flex()
                .items_center()
                .justify_center()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_update_dialog(window, cx);
                    }),
                )
                .child(modal_shell::backdrop(hsla(
                    0.,
                    0.,
                    0.,
                    modal_shell::scrim_alpha(p.is_dark),
                )))
                .child(modal_shell::centered().child(card)),
        )
    }
}

fn release_notes_text_style(size: f32, line_height: f32, color: Hsla, weight: FontWeight) -> TextStyle {
    let mut style = TextStyle::default();
    style.color = color;
    style.font_size = px(size).into();
    style.line_height = relative(line_height);
    style.font_weight = weight;
    style
}

/// 把结构化行内片段渲染成真实粗体/行内代码/链接样式，绝不把 Markdown 符号漏给用户。
fn render_spans(
    spans: &[ReleaseNoteSpan],
    base: &TextStyle,
    fallback_weight: FontWeight,
    p: &crate::palette::Palette,
    ms: &SettingsStyle,
) -> Div {
    let mut text = String::new();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        let end = text.len();
        if end <= start
            || (!span.strong && !span.italic && !span.strike && !span.code && span.link.is_none())
        {
            continue;
        }
        let mut style = HighlightStyle::default();
        if span.strong {
            style.font_weight = Some(FontWeight::SEMIBOLD);
        } else if fallback_weight == FontWeight::SEMIBOLD {
            style.font_weight = Some(fallback_weight);
        }
        if span.italic {
            style.font_style = Some(FontStyle::Italic);
        }
        if span.strike {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(ms.text3),
            });
        }
        if span.code {
            style.background_color = Some(ms.seg_bg);
            style.color = Some(ms.text_strong);
        }
        if span.link.is_some() {
            style.color = Some(p.accent);
            style.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(p.accent),
                wavy: false,
            });
        }
        highlights.push((start..end, style));
    }
    let styled = StyledText::new(text).with_default_highlights(base, highlights);
    div()
        .w_full()
        .min_w(px(0.))
        .whitespace_normal()
        .child(styled)
}

fn render_release_notes(
    blocks: &[ReleaseNoteBlock],
    p: &crate::palette::Palette,
    ms: &SettingsStyle,
) -> Div {
    if blocks.is_empty() {
        return v_flex().w_full().min_w(px(0.)).child(
            div()
                .text_size(px(13.))
                .line_height(relative(1.5))
                .text_color(ms.text3)
                .child(crate::i18n::t("暂无更新说明")),
        );
    }
    let mut col = v_flex().w_full().min_w(px(0.)).gap(px(7.));
    for (index, block) in blocks.iter().enumerate() {
        match block {
            ReleaseNoteBlock::Heading { level, spans } => {
                let (size, lh, color) = match level {
                    1 => (14.5, 1.35, ms.text_strong),
                    2 => (13.5, 1.35, ms.text_strong),
                    _ => (12.5, 1.35, ms.text2),
                };
                let base = release_notes_text_style(size, lh, color, FontWeight::SEMIBOLD);
                let el = render_spans(spans, &base, FontWeight::SEMIBOLD, p, ms);
                col = col.child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .when(index > 0, |d| d.pt(px(6.)))
                        .child(el),
                );
            }
            ReleaseNoteBlock::Paragraph { spans } => {
                let base = release_notes_text_style(13., 1.55, ms.text, FontWeight::NORMAL);
                col = col.child(render_spans(spans, &base, FontWeight::NORMAL, p, ms));
            }
            ReleaseNoteBlock::ListItem {
                ordered,
                marker,
                indent,
                spans,
            } => {
                let base = release_notes_text_style(13., 1.55, ms.text, FontWeight::NORMAL);
                let marker_text = if *ordered {
                    marker.clone()
                } else {
                    "•".to_string()
                };
                let marker_w = if *ordered { 22. } else { 14. };
                col = col.child(
                    h_flex()
                        .w_full()
                        .min_w(px(0.))
                        .items_start()
                        .gap(px(6.))
                        .pl(px(*indent as f32 * 14.))
                        .child(
                            div()
                                .w(px(marker_w))
                                .flex_shrink_0()
                                .text_size(px(13.))
                                .line_height(relative(1.55))
                                .text_color(ms.text3)
                                .child(marker_text),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .child(render_spans(
                                    spans,
                                    &base,
                                    FontWeight::NORMAL,
                                    p,
                                    ms,
                                )),
                        ),
                );
            }
            ReleaseNoteBlock::Code { text } => {
                col = col.child(
                    v_flex()
                        .w_full()
                        .min_w(px(0.))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(ms.seg_bg)
                        .px(px(10.))
                        .py(px(8.))
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .font_family("Consolas")
                                .text_size(px(12.))
                                .line_height(relative(1.5))
                                .text_color(ms.text)
                                .child(text.clone()),
                        ),
                );
            }
            ReleaseNoteBlock::Table { headers, rows } => {
                let header_base =
                    release_notes_text_style(12., 1.4, ms.text2, FontWeight::SEMIBOLD);
                let cell_base =
                    release_notes_text_style(12.5, 1.45, ms.text, FontWeight::NORMAL);
                let cols = headers.len();
                let mut table = v_flex()
                    .w_full()
                    .min_w(px(0.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(ms.seg_bg)
                    .px(px(10.))
                    .py(px(8.))
                    .gap(px(5.));
                let mut header_row = h_flex().w_full().min_w(px(0.)).items_start().gap(px(10.));
                for cell in headers {
                    header_row = header_row.child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .child(render_spans(
                                cell,
                                &header_base,
                                FontWeight::SEMIBOLD,
                                p,
                                ms,
                            )),
                    );
                }
                table = table.child(header_row);
                for (row_index, row) in rows.iter().enumerate() {
                    let row_cols = cols.max(row.len());
                    let mut row_el = h_flex().w_full().min_w(px(0.)).items_start().gap(px(10.));
                    for col_index in 0..row_cols {
                        let spans = row.get(col_index).map(Vec::as_slice).unwrap_or(&[]);
                        row_el = row_el.child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .child(render_spans(
                                    spans,
                                    &cell_base,
                                    FontWeight::NORMAL,
                                    p,
                                    ms,
                                )),
                        );
                    }
                    table = table.child(if row_index > 0 {
                        row_el.pt(px(5.))
                    } else {
                        row_el
                    });
                }
                col = col.child(table);
            }
        }
    }
    col
}
