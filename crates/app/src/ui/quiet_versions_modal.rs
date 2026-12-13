//! Quiet 版本历史弹窗：列出条目目录 `versions/` 下的快照（时间 / rev / 大小 / 来源），
//! 点开只读查看完整正文快照与批注清单。视觉与「导出到 Quiet」弹窗同源。

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::api::{ItemId, QuietVersion};
use crate::bg::Job;
use crate::palette::{alpha_mul, RADIUS_CARD, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_DIALOG};
use crate::ui::widgets::*;
use crate::AppView;

const DIALOG_W: f32 = 640.0;
const DIALOG_H: f32 = 620.0;
const LIST_H: f32 = 372.0;
const ROW_H: f32 = 44.0;

pub(crate) struct QuietVersionsDialog {
    pub id: ItemId,
    pub title: String,
    pub loading: bool,
    pub error: Option<String>,
    pub versions: Vec<QuietVersion>,
    pub selected: Option<QuietVersionView>,
}

pub(crate) struct QuietVersionView {
    pub file: String,
    pub rev: String,
    pub synced_at: i64,
    pub loading: bool,
    pub error: Option<String>,
    pub content: String,
}

/// 版本列表时间：`2026-12-12 21:56:07`；只用于版本卡，不做相对时间。
pub(crate) fn fmt_stamp(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

/// rev 太长时只展示前 10 位。
pub(crate) fn short_rev(rev: &str) -> String {
    let short: String = rev.chars().take(10).collect();
    if short.is_empty() {
        "—".to_string()
    } else {
        short
    }
}

impl AppView {
    pub fn open_quiet_versions(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let title = self
            .clip_reader
            .as_ref()
            .filter(|clip| clip.id == id)
            .and_then(|clip| clip.item.as_ref().map(|item| item.title.clone()))
            .or_else(|| {
                self.items
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.title.clone())
            })
            .unwrap_or_else(|| "Quiet 版本".to_string());
        self.quiet_versions = Some(QuietVersionsDialog {
            id: id.clone(),
            title,
            loading: true,
            error: None,
            versions: Vec::new(),
            selected: None,
        });
        self.bg.send(Job::QuietVersions(id));
        cx.notify();
    }

    pub fn close_quiet_versions(&mut self) {
        self.quiet_versions = None;
    }

    /// Esc：先退出只读查看，再关弹窗。
    pub fn quiet_versions_escape(&mut self) {
        let viewing = self
            .quiet_versions
            .as_ref()
            .map(|dlg| dlg.selected.is_some())
            .unwrap_or(false);
        if viewing {
            self.quiet_versions_back();
        } else {
            self.close_quiet_versions();
        }
    }

    pub fn quiet_versions_back(&mut self) {
        if let Some(dlg) = &mut self.quiet_versions {
            dlg.selected = None;
        }
    }

    pub fn handle_quiet_versions(
        &mut self,
        id: ItemId,
        result: std::result::Result<Vec<QuietVersion>, String>,
    ) {
        let Some(dlg) = &mut self.quiet_versions else {
            return;
        };
        if dlg.id != id {
            return;
        }
        dlg.loading = false;
        match result {
            Ok(versions) => {
                dlg.error = None;
                dlg.versions = versions;
            }
            Err(e) => dlg.error = Some(e),
        }
    }

    pub fn select_quiet_version(&mut self, file: String) {
        let Some(dlg) = &mut self.quiet_versions else {
            return;
        };
        let Some(meta) = dlg.versions.iter().find(|v| v.file == file) else {
            return;
        };
        let id = dlg.id.clone();
        dlg.selected = Some(QuietVersionView {
            file: file.clone(),
            rev: meta.rev.clone(),
            synced_at: meta.synced_at,
            loading: true,
            error: None,
            content: String::new(),
        });
        self.bg.send(Job::QuietVersionRead { id, file });
    }

    pub fn handle_quiet_version_content(
        &mut self,
        id: ItemId,
        file: String,
        result: std::result::Result<String, String>,
    ) {
        let Some(dlg) = &mut self.quiet_versions else {
            return;
        };
        if dlg.id != id {
            return;
        }
        let Some(view) = dlg.selected.as_mut().filter(|view| view.file == file) else {
            return;
        };
        view.loading = false;
        match result {
            Ok(content) => view.content = content,
            Err(e) => view.error = Some(e),
        }
    }

    pub fn render_quiet_versions_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let dlg = self.quiet_versions.as_ref()?;
        let p = self.palette;
        let title = dlg.title.clone();
        let loading = dlg.loading;
        let error = dlg.error.clone();
        let versions = dlg.versions.clone();
        let selected = dlg.selected.as_ref().map(|view| {
            (
                view.file.clone(),
                view.rev.clone(),
                view.synced_at,
                view.loading,
                view.error.clone(),
                view.content.clone(),
            )
        });

        // ---- 顶栏 ----
        let subtitle = if selected.is_some() {
            "版本快照 · 只读查看".to_string()
        } else {
            "每次 Quiet 正文或批注变化都会存一份快照".to_string()
        };
        let header = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(12.))
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("Quiet 版本历史"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!("{title} · {subtitle}")),
                    ),
            )
            .child({
                let hover = self.hover_value("qv:close");
                div()
                    .id("qv:close")
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 14., p.text_secondary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qv:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_versions();
                        cx.notify();
                    }))
            });

        // ---- 正文：列表 / 只读快照 ----
        let mut body = v_flex()
            .id("qv:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(24.))
            .py(px(14.))
            .gap(px(10.));

        if let Some(err) = error {
            body = body.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(RADIUS_CARD))
                    .bg(alpha_mul(p.danger, 0.10))
                    .border_1()
                    .border_color(alpha_mul(p.danger, 0.32))
                    .child(icon_el(IconName::CircleAlert, 14., p.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.danger)
                            .child(err),
                    ),
            );
        }

        if let Some((file, rev, synced_at, view_loading, view_error, content)) = selected {
            // 返回行
            let back_hover = self.hover_value("qv:back");
            body = body.child(
                h_flex()
                    .id("qv:back")
                    .gap(px(6.))
                    .items_center()
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, back_hover))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(icon_el(IconName::ChevronLeft, 13., p.text_secondary))
                    .child("返回版本列表")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qv:back", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.quiet_versions_back();
                        cx.notify();
                    })),
            );
            body = body.child(
                h_flex()
                    .gap(px(8.))
                    .items_baseline()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(fmt_stamp(synced_at)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(format!("rev {}", short_rev(&rev))),
                    ),
            );
            let view_box = v_flex()
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .p(px(14.))
                .gap(px(4.));
            let view_box = if view_loading {
                view_box
                    .h(px(180.))
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child("正在读取快照…"),
                    )
            } else if let Some(err) = view_error {
                view_box.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.5))
                        .text_color(p.danger)
                        .child(err),
                )
            } else {
                view_box.child(
                    div()
                        .text_size(px(12.5))
                        .line_height(relative(1.65))
                        .text_color(p.text)
                        .child(content),
                )
            };
            let _ = file;
            body = body.child(view_box);
        } else if loading {
            body = body.child(
                v_flex()
                    .w_full()
                    .h(px(160.))
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child("正在读取版本列表…"),
                    ),
            );
        } else if versions.is_empty() {
            body = body.child(
                v_flex()
                    .w_full()
                    .h(px(160.))
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(icon_el(IconName::FileClock, 16., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child("还没有版本快照"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child("在 Quiet 里修改正文或批注后，下次启动会自动存档"),
                    ),
            );
        } else {
            let mut list = v_flex()
                .id("qv:list")
                .max_h(px(LIST_H))
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .p(px(4.))
                .gap(px(2.))
                .overflow_y_scrollbar();
            for (ix, version) in versions.iter().enumerate() {
                let key = format!("qv:row:{}", version.file);
                let hover = self.hover_value(&key);
                let file = version.file.clone();
                let mut row = h_flex()
                    .id(key.clone())
                    .h(px(ROW_H))
                    .flex_shrink_0()
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(crate::palette::concentric_radius(RADIUS_CARD, 4.)))
                    .bg(alpha_mul(p.hover, hover))
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(RADIUS_CHIP))
                            .bg(p.accent_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.accent)
                                    .child(format!("{}", versions.len() - ix)),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(fmt_stamp(version.synced_at)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(format!(
                                        "rev {} · {}",
                                        short_rev(&version.rev),
                                        crate::video_intake::bytes_label(version.bytes)
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(180.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(version.doc.clone()),
                    )
                    .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_quiet_version(file.clone());
                        cx.notify();
                    }));
                list = list.child(row);
            }
            body = body.child(list);
        }

        // ---- 壳层 ----
        let shell_w = DIALOG_W.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 48.0).clamp(360.0, DIALOG_H);
        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .h(px(shell_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.quiet_versions_escape();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        shell = shell.child(header).child(body);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_quiet_versions();
                        cx.notify();
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(hsla(0., 0., 0.04, 0.48)))
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(shell),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{fmt_stamp, short_rev};

    #[test]
    fn short_rev_truncates_and_handles_empty() {
        assert_eq!(short_rev("49144bb96a47"), "49144bb96a");
        assert_eq!(short_rev("abc"), "abc");
        assert_eq!(short_rev(""), "—");
    }

    #[test]
    fn fmt_stamp_renders_local_datetime() {
        let text = fmt_stamp(1_700_000_000_000);
        assert_eq!(text.len(), "2023-11-15 06:13:20".len(), "{text}");
        assert!(text.contains('-') && text.contains(':'), "{text}");
    }
}
