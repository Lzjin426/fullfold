//! 30 天版本历史弹窗（M3c）：设置页与阅读器页头共享的模态层。
//!
//! 左侧时间线 + 右侧只读正文预览；恢复走 bg 任务，成功后刷新历史并选中新的
//! 当前版本。表单/遮罩/按钮全部复用共享原语，按键只在弹窗层内裁决。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{
    alpha_mul, cloud_card_bg, mix, RADIUS_CARD, RADIUS_DIALOG,
};
use crate::state::cloud_sync::{
    cloud_now_ms, format_cloud_day_time, history_step_selection, CloudHistoryFocus,
    CloudHistoryKeyAction, VersionPreviewState,
};
use crate::ui::settings_modal::{button_shell, SettingsButtonKind, SettingsStyle};
use crate::ui::shared::modal_shell;
use crate::ui::widgets::{icon_el, with_hairline_border, with_hairline_border_stateful};
use crate::AppView;

const HISTORY_W: f32 = 760.0;
const TIMELINE_W: f32 = 208.0;

impl AppView {
    /// 顶部/根渲染的版本历史模态：未打开返回 `None`。
    pub(crate) fn render_cloud_history_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.cloud_sync.history_open {
            return None;
        }
        if self.cloud_sync.history_focus_pending {
            self.cloud_sync.history_focus_pending = false;
            self.focus_cloud_history_target(window, cx);
        }
        Some(self.build_cloud_history_modal(window, cx))
    }

    fn build_cloud_history_modal(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let now_ms = cloud_now_ms();
        let loading = self.cloud_sync.history_loading;
        let error = self.cloud_sync.history_error.clone();
        let history = self.cloud_sync.history.clone();
        let selected = self.cloud_sync.history_selected.clone();
        let restoring = self.cloud_sync.history_restoring;
        let action_error = self.cloud_sync.history_action_error.clone();
        let action_message = self.cloud_sync.history_action_message.clone();
        let restore_enabled = self.cloud_sync.history_restore_enabled();
        let article_title = self.cloud_sync.history_article_title.clone();
        let has_article = self.cloud_sync.history_article_dir.is_some();
        let card_w = HISTORY_W.min((self.viewport_w - 32.0).max(340.0));
        let card_h = (self.viewport_h - 80.0).clamp(360.0, 560.0);
        let active = self.active_tip();

        // ---- 关闭按钮 ----
        let close_key = "cloud-history:close";
        let close_hover = self.hover_value(close_key);
        let close_btn = div()
            .id(close_key)
            .track_focus(&self.cloud_history_focus_close)
            .aria_label("关闭版本历史")
            .flex_shrink_0()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(14.))
            .bg(alpha_mul(s.hover, close_hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(IconName::X, 14., mix(s.text2, s.text_strong, close_hover)))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("cloud-history:close", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.cloud_sync_close_history(window, cx);
            }));
        #[cfg(feature = "devtools")]
        let close_btn = close_btn.relative().child(crate::devtools::rect_probe(
            self.devtools_hub.rects.history_close_btn.clone(),
        ));
        let close_btn = crate::ui::tooltip::with_icon_tip(
            close_btn,
            &p,
            active,
            close_key,
            crate::ui::tooltip::TipPlacement::BelowRight,
            "关闭版本历史",
            None,
        );

        // ---- 恢复主按钮 ----
        let restore_key = "cloud-history:restore";
        let restore_hover = self.hover_value(restore_key);
        let restore_label = if restoring {
            "正在恢复…"
        } else {
            "恢复到此版本"
        };
        let mut restore_btn = button_shell(
            &s,
            restore_key,
            SettingsButtonKind::Primary,
            restore_hover,
            restore_enabled,
        )
        .track_focus(&self.cloud_history_focus_restore)
        .aria_label("恢复到此版本")
        .flex_shrink_0()
        .child(restore_label);
        if restore_enabled {
            restore_btn = restore_btn
                .cursor_pointer()
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("cloud-history:restore", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.restore_selected_cloud_version(cx);
                }));
        }
        #[cfg(feature = "devtools")]
        {
            restore_btn = restore_btn.relative().child(crate::devtools::rect_probe(
                self.devtools_hub.rects.history_restore_btn.clone(),
            ));
        }

        // ---- 顶部说明 ----
        let header = v_flex()
            .w_full()
            .flex_shrink_0()
            .gap(px(10.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .items_center()
                            .gap(px(7.))
                            .child(icon_el(IconName::Clock3, 17., s.text))
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.text_strong)
                                    .child("30 天版本历史"),
                            ),
                    )
                    .child(close_btn),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(relative(1.45))
                            .text_color(s.text2)
                            .child("恢复会新增一个版本，原有记录仍保留。"),
                    )
                    .child(restore_btn),
            );
        let header = if let Some(message) = action_error {
            header.child(
                div()
                    .w_full()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.warn_text)
                    .child(message),
            )
        } else if let Some(message) = action_message {
            header.child(
                div()
                    .w_full()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.ok_dot)
                    .child(message),
            )
        } else {
            header
        };

        // ---- 主体：空/错误/加载/时间线 + 预览 ----
        let body: Div = if loading && history.is_empty() {
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(icon_el(IconName::LoaderCircle, 16., s.text3))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(s.text3)
                        .child("正在读取版本历史…"),
                )
        } else if let Some(error) = error.filter(|_| history.is_empty()) {
            let retry_key = "cloud-history:retry";
            let retry_hover = self.hover_value(retry_key);
            let retry = button_shell(
                &s,
                retry_key,
                SettingsButtonKind::Secondary,
                retry_hover,
                true,
            )
            .cursor_pointer()
            .child("重试")
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("cloud-history:retry", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync_request_history(true, cx);
            }));
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(
                    div()
                        .max_w(px(420.))
                        .text_size(px(12.))
                        .line_height(relative(1.45))
                        .text_color(s.warn_text)
                        .child(error),
                )
                .child(retry)
        } else if history.is_empty() {
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .child(icon_el(IconName::Clock3, 22., s.text3))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(s.text2)
                        .child("暂无旧版本，下一次修改后会自动保留。"),
                )
        } else {
            self.build_history_body(
                &s,
                now_ms,
                &history,
                selected.as_deref(),
                has_article,
                article_title.as_deref(),
                cx,
            )
        };

        let card = v_flex()
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(RADIUS_DIALOG))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .p(px(18.))
            .gap(px(12.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body);
        #[cfg(feature = "devtools")]
        let card = card.relative().child(crate::devtools::rect_probe(
            self.devtools_hub.rects.history_modal.clone(),
        ));

        modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.cloud_sync_close_history(window, cx);
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(modal_shell::backdrop(hsla(
                0.,
                0.,
                0.,
                modal_shell::scrim_alpha(s.is_dark),
            )))
            .child(modal_shell::centered().child(card))
    }

    #[allow(clippy::too_many_arguments)]
    fn build_history_body(
        &mut self,
        s: &SettingsStyle,
        now_ms: i64,
        history: &[fullfold_core::sync::VersionEntry],
        selected: Option<&str>,
        has_article: bool,
        article_title: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let mut list = v_flex()
            .id("cloud-history:list")
            .track_focus(&self.cloud_history_focus_list)
            .aria_label("版本时间线")
            .w(px(TIMELINE_W))
            .h_full()
            .flex_shrink_0()
            .gap(px(2.))
            .pr(px(2.))
            .overflow_y_scrollbar();
        for entry in history {
            let key = format!("cloud-history:row:{}", entry.commit);
            let hover = self.hover_value(&key);
            let is_selected = selected == Some(entry.commit.as_str());
            let time = format_cloud_day_time(entry.time_ms, now_ms);
            let time_label = if entry.current {
                format!("{time} · 当前")
            } else {
                time
            };
            let device = entry.device_name.trim().to_string();
            let summary = if entry.summary.trim().is_empty() {
                entry.message.trim().to_string()
            } else {
                entry.summary.trim().to_string()
            };
            let commit = entry.commit.clone();
            let row = v_flex()
                .id(key.clone())
                .w_full()
                .flex_shrink_0()
                .gap(px(2.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(if is_selected {
                    s.nav_active_bg
                } else {
                    alpha_mul(s.hover, hover)
                })
                .when(is_selected, |d| with_hairline_border_stateful(d, s.border_focus))
                .cursor_pointer()
                .on_hover(cx.listener({
                    let key = key.clone();
                    move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.cloud_sync.history_focus = CloudHistoryFocus::List;
                    this.cloud_sync.select_history_version(commit.clone());
                    this.request_history_preview_if_needed(commit.clone(), cx);
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .font_weight(if is_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(s.text_strong)
                                .child(time_label),
                        )
                        .when(entry.current, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.5))
                                    .text_color(s.text2)
                                    .child("当前"),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.))
                        .text_color(s.text2)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(if device.is_empty() {
                            summary.clone()
                        } else if summary.is_empty() {
                            device
                        } else {
                            format!("{device} · {summary}")
                        }),
                );
            list = list.child(row);
        }

        let selected_entry = selected.and_then(|commit| {
            history
                .iter()
                .find(|entry| entry.commit == commit)
                .cloned()
        });
        let preview_panel: Div = if let Some(entry) = selected_entry {
            let state = self
                .cloud_sync
                .history_previews
                .get(&entry.commit)
                .cloned();
            let title = match &state {
                Some(VersionPreviewState::Ready(preview)) => preview
                    .title
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| article_title.map(str::to_string))
                    .unwrap_or_else(|| "正文预览".to_string()),
                _ => article_title
                    .map(str::to_string)
                    .unwrap_or_else(|| "正文预览".to_string()),
            };
            let time = format_cloud_day_time(entry.time_ms, now_ms);
            let meta = if entry.device_name.trim().is_empty() {
                time
            } else {
                format!("{} · {time}", entry.device_name.trim())
            };
            let mut content = v_flex()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .gap(px(8.))
                .child(
                    div()
                        .w_full()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.text_strong)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.))
                        .text_color(s.text2)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(meta),
                )
                .child(div().w_full().h(px(1.)).bg(s.divider));
            if !has_article {
                content = content.child(
                    div()
                        .flex_1()
                        .w_full()
                        .text_size(px(12.))
                        .line_height(relative(1.45))
                        .text_color(s.text2)
                        .child("打开一篇文章后，可在这里预览各版本正文。"),
                );
            } else {
                match state {
                    None | Some(VersionPreviewState::Loading) => {
                        content = content.child(
                            h_flex()
                                .flex_1()
                                .w_full()
                                .items_center()
                                .justify_center()
                                .gap(px(7.))
                                .child(icon_el(IconName::LoaderCircle, 15., s.text3))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(s.text3)
                                        .child("正在读取预览…"),
                                ),
                        );
                    }
                    Some(VersionPreviewState::Failed(message)) => {
                        let retry_key = "cloud-history:preview-retry";
                        let retry_hover = self.hover_value(retry_key);
                        let commit = entry.commit.clone();
                        let retry = button_shell(
                            s,
                            retry_key,
                            SettingsButtonKind::Secondary,
                            retry_hover,
                            true,
                        )
                        .cursor_pointer()
                        .child("重试")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "cloud-history:preview-retry",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.retry_history_preview(commit.clone(), cx);
                        }));
                        content = content.child(
                            v_flex()
                                .flex_1()
                                .w_full()
                                .items_center()
                                .justify_center()
                                .gap(px(9.))
                                .child(
                                    div()
                                        .max_w(px(360.))
                                        .text_size(px(12.))
                                        .line_height(relative(1.45))
                                        .text_color(s.warn_text)
                                        .child(message),
                                )
                                .child(retry),
                        );
                    }
                    Some(VersionPreviewState::Ready(preview)) => {
                        content = content.child(
                            div()
                                .flex_1()
                                .min_h(px(0.))
                                .w_full()
                                .overflow_hidden()
                                .child(
                                    TextView::markdown(
                                        SharedString::from(format!(
                                            "cloud-history:preview:{}",
                                            entry.commit
                                        )),
                                        SharedString::from(preview.content_md),
                                    )
                                    .selectable(true)
                                    .scrollable(true)
                                    .size_full(),
                                ),
                        );
                    }
                }
            }
            let panel = v_flex()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .h_full()
                .p(px(14.))
                .rounded(px(RADIUS_CARD))
                .bg(cloud_card_bg(p.is_dark))
                .child(content);
            with_hairline_border(panel, s.border_soft)
        } else {
            let panel = v_flex()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .h_full()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS_CARD))
                .bg(cloud_card_bg(p.is_dark))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(s.text3)
                        .child("选择左侧版本查看正文预览。"),
                );
            with_hairline_border(panel, s.border_soft)
        };

        let list = if let Some(error) = self.cloud_sync.history_error.clone() {
            list.child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(11.))
                    .line_height(relative(1.45))
                    .text_color(s.warn_text)
                    .child(error),
            )
        } else {
            list
        };
        h_flex()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .gap(px(12.))
            .items_start()
            .child(list)
            .child(preview_panel)
    }

    fn focus_cloud_history_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.cloud_sync.history_focus {
            CloudHistoryFocus::Close => self.cloud_history_focus_close.focus(window, cx),
            CloudHistoryFocus::Restore => self.cloud_history_focus_restore.focus(window, cx),
            CloudHistoryFocus::List => self.cloud_history_focus_list.focus(window, cx),
        }
    }

    /// 版本历史弹窗按键裁决：Tab 留在层内、Esc 只关本层、上下切换选中。
    pub(crate) fn handle_cloud_history_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.cloud_sync.history_open {
            return false;
        }
        match self.cloud_sync.history_key_action(ev) {
            CloudHistoryKeyAction::Consume => {}
            CloudHistoryKeyAction::Close => {
                self.cloud_sync_close_history(window, cx);
            }
            CloudHistoryKeyAction::CycleFocus { backwards } => {
                self.cloud_sync.cycle_history_focus(backwards);
                self.focus_cloud_history_target(window, cx);
                cx.notify();
            }
            CloudHistoryKeyAction::Restore => {
                self.restore_selected_cloud_version(cx);
            }
            CloudHistoryKeyAction::SelectPrev => {
                self.select_adjacent_history(true, cx);
            }
            CloudHistoryKeyAction::SelectNext => {
                self.select_adjacent_history(false, cx);
            }
        }
        true
    }

    fn select_adjacent_history(&mut self, previous: bool, cx: &mut Context<Self>) {
        let next = history_step_selection(
            &self.cloud_sync.history,
            self.cloud_sync.history_selected.as_deref(),
            previous,
        );
        if let Some(commit) = next {
            self.cloud_sync.select_history_version(commit.clone());
            self.request_history_preview_if_needed(commit, cx);
            cx.notify();
        }
    }

    /// 触发恢复选中版本（仅当按钮可用）。
    pub(crate) fn restore_selected_cloud_version(&mut self, cx: &mut Context<Self>) {
        if !self.cloud_sync.history_restore_enabled() || !self.cloud_sync_available() {
            return;
        }
        let Some(commit) = self.cloud_sync.history_selected.clone() else {
            return;
        };
        self.cloud_sync.history_restoring = true;
        self.cloud_sync.history_action_error = None;
        self.cloud_sync.history_action_message = None;
        self.cloud_sync_restore_version(commit, cx);
        cx.notify();
    }
}
