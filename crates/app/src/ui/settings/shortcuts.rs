//! 设置 → 快捷键：复用 `keymap::COMMANDS` 唯一真相源渲染分组键帽、实时过滤搜索、
//! 点按录制改键 + 冲突替换 + 单项/全部恢复默认，并支持全局热键开关。

use gpui_kit::component::input::Input;

use super::rows::*;
use super::*;
use crate::keymap::{self, Chord, EffectiveRow, PendingConflict};
use crate::palette::alpha_mul;
use crate::platform::{caps, PlatformCaps};

fn keycap_visual(s: &SettingsStyle, label: &str, muted: bool) -> Div {
    div()
        .min_w(px(22.))
        .h(px(22.))
        .px(px(6.))
        .rounded(px(5.5))
        .bg(if muted { s.group_bg } else { s.control_bg })
        .border_1()
        .border_color(s.border_soft)
        .when(!muted, |d| d.shadow(s.seg_thumb_shadow.clone()))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if muted { s.text2 } else { s.text_strong })
        .child(label.to_string())
}

fn keycaps_row(s: &SettingsStyle, chord: &Chord, platform: PlatformCaps, muted: bool) -> Div {
    let mut row = h_flex().items_center().gap(px(4.)).flex_shrink_0();
    for cap in chord.keycaps(platform) {
        row = row.child(keycap_visual(s, &cap, muted));
    }
    row
}

fn conflict_target_label(conflict: &PendingConflict) -> String {
    keymap::find_command(conflict.conflict_id)
        .map(|spec| crate::i18n::t(spec.label).to_string())
        .unwrap_or_default()
}

impl AppView {
    fn render_conflict_line(
        &mut self,
        s: &SettingsStyle,
        conflict: &PendingConflict,
        cx: &mut Context<Self>,
    ) -> Div {
        let replace_id = format!("set:shortcut:{}:replace", conflict.command_id);
        let cancel_id = format!("set:shortcut:{}:cancel-conflict", conflict.command_id);
        let replace_hover = self.hover_value(&replace_id);
        let cancel_hover = self.hover_value(&cancel_id);
        let msg = crate::i18n::tf(
            "与「{label}」冲突",
            &[("label", conflict_target_label(conflict))],
        );
        let replace_key = replace_id.clone();
        let cancel_key = cancel_id.clone();
        h_flex()
            .items_center()
            .gap(px(8.))
            .pl(px(1.))
            .py(px(2.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.5))
                    .text_color(warn_text(s))
                    .child(msg),
            )
            .child(
                small_button(s, &replace_id, crate::i18n::t("替换"), replace_hover)
                    .h(px(24.))
                    .px(px(9.))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&replace_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.confirm_shortcut_conflict(cx);
                    })),
            )
            .child(
                ghost_button(s, &cancel_id, crate::i18n::t("取消"), cancel_hover)
                    .h(px(24.))
                    .px(px(8.))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&cancel_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.dismiss_shortcut_conflict(cx);
                    })),
            )
    }

    /// 录制被拒时的原地温和提示（仅当前正在录制的命令行显示）。
    fn render_recording_error_line(&self, s: &SettingsStyle, command_id: &str) -> Option<Div> {
        if self.window_controls.shortcut_recording.as_deref() != Some(command_id) {
            return None;
        }
        let key = self.window_controls.shortcut_recording_error?;
        Some(
            div()
                .pl(px(1.))
                .py(px(2.))
                .text_size(px(11.5))
                .text_color(warn_text(s))
                .child(crate::i18n::t(key)),
        )
    }

    /// 行右侧键帽区：可点击录制、录制中提示、冲突候选键帽、自定义后的单项重置。
    fn shortcut_key_area(
        &mut self,
        s: &SettingsStyle,
        row: &EffectiveRow,
        platform: PlatformCaps,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = row.spec.id;
        let editable = row.spec.editable
            && (!row.spec.is_system() || crate::hotkey::unavailable_reason().is_none());
        let recording = self.window_controls.shortcut_recording.as_deref() == Some(id);
        let pending = self
            .window_controls
            .shortcut_conflict
            .clone()
            .filter(|c| c.command_id == id);
        let keys_id = format!("set:shortcut:{id}:keys");
        let keys_hover = self.hover_value(&keys_id);
        let mut area = h_flex().items_center().gap(px(6.)).flex_shrink_0();

        if recording {
            area = area.child(
                h_flex()
                    .id(keys_id)
                    .h(px(26.))
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded(px(6.))
                    .bg(s.control_bg)
                    .border_1()
                    .border_color(s.border_focus)
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("按下新快捷键…")),
                    )
                    .child(keycap_visual(s, "Esc", false))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(s.text3)
                            .child(crate::i18n::t("取消")),
                    ),
            );
        } else if let Some(conflict) = &pending {
            area = area.child(
                h_flex()
                    .h(px(26.))
                    .px(px(8.))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .bg(alpha_mul(s.danger, 0.06))
                    .border_1()
                    .border_color(alpha_mul(s.danger, 0.45))
                    .items_center()
                    .child(keycaps_row(s, &conflict.chord, platform, false)),
            );
        } else {
            let mut keys = h_flex()
                .id(keys_id.clone())
                .h(px(26.))
                .px(px(6.))
                .gap(px(4.))
                .rounded(px(6.))
                .items_center()
                .when(editable, |d| {
                    d.cursor_pointer()
                        .bg(alpha_mul(s.hover, keys_hover))
                })
                .child(match &row.chord {
                    Some(chord) => keycaps_row(s, chord, platform, !editable),
                    None => keycap_visual(s, crate::i18n::t("未设置"), !editable),
                });
            if editable {
                keys = keys
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&keys_id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.begin_shortcut_recording(id, window, cx);
                    }));
            }
            area = area.child(keys);
        }

        if row.custom && !recording {
            let reset_id = format!("set:shortcut:{id}:reset");
            let reset_hover = self.hover_value(&reset_id);
            let reset_key = reset_id.clone();
            area = area.child(
                button_shell(
                    s,
                    &reset_id,
                    SettingsButtonKind::Ghost,
                    reset_hover,
                    true,
                )
                .h(px(24.))
                .px(px(6.))
                .gap(px(4.))
                .text_size(px(11.))
                .text_color(crate::palette::mix(s.text3, s.text_strong, reset_hover))
                .child(icon_el(IconName::RotateCcw, 11.5, s.text3))
                .child(crate::i18n::t(if row.spec.default_chord.is_empty() { "清除" } else { "重置" }))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&reset_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.reset_shortcut_command(id, cx);
                    }),
                ),
            );
        }
        area
    }

    fn render_shortcut_row(
        &mut self,
        s: &SettingsStyle,
        row: &EffectiveRow,
        platform: PlatformCaps,
        cx: &mut Context<Self>,
    ) -> Div {
        let pending = self
            .window_controls
            .shortcut_conflict
            .clone()
            .filter(|c| c.command_id == row.spec.id);
        let conflict_line = pending
            .as_ref()
            .map(|conflict| self.render_conflict_line(s, conflict, cx));
        let mut key_area = self.shortcut_key_area(s, row, platform, cx);
        let capture = row.spec.id == crate::hotkey::CAPTURE;
        if capture {
            let unavailable = crate::hotkey::unavailable_reason().is_some();
            key_area = key_area.child(ink_switch(s, self.settings.global_capture_hotkey && !unavailable));
        }
        let row_body = h_flex()
            .id(if capture { "set:shortcuts:global-hotkey".into() } else { format!("set:shortcut:{}", row.spec.id) })
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(s.text)
                    .child(crate::i18n::t(row.spec.label)),
            )
            .child(key_area)
            .when(capture && crate::hotkey::unavailable_reason().is_none(), |row| {
                row.cursor_pointer().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_global_capture(cx);
                }))
            });
        let mut item = v_flex()
            .min_h(px(36.))
            .px(px(12.))
            .py(px(6.))
            .gap(px(2.))
            .child(row_body);
        if row.spec.is_system() && (row.chord.is_some() || capture) {
            let id = row.spec.id;
            let runtime_error = if capture && !self.settings.global_capture_hotkey {
                None
            } else {
                cx.try_global::<crate::hotkey::Runtime>().and_then(|runtime| runtime.error(id))
                    .filter(|reason| Some(*reason) != crate::hotkey::unavailable_reason())
            };
            if let Some(reason) = runtime_error {
                let retryable = cx
                    .try_global::<crate::hotkey::Runtime>()
                    .is_some_and(|runtime| runtime.can_retry(id));
                let description = if reason == crate::hotkey::FAILED {
                    let keys = row
                        .chord
                        .as_ref()
                        .map(|chord| chord.label(platform))
                        .unwrap_or_default();
                    crate::i18n::tf(
                        "{keys} 已被占用，请关闭占用它的应用或换一组按键",
                        &[("keys", keys)],
                    )
                } else {
                    crate::i18n::t(reason).to_string()
                };
                let mut line = h_flex().items_center().gap(px(8.)).child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(11.5))
                        .text_color(warn_text(s))
                        .child(description),
                );
                if retryable {
                    let retry_id = format!("set:shortcut:{id}:retry");
                    let retry_hover = self.hover_value(&retry_id);
                    let retry_key = retry_id.clone();
                    line = line.child(
                        ghost_button(s, &retry_id, crate::i18n::t("重试"), retry_hover)
                            .h(px(24.))
                            .px(px(8.))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&retry_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.retry_system_hotkey(id, cx);
                            })),
                    );
                }
                item = item.child(line);
            } else {
                let description = if capture && self.settings.global_capture_hotkey {
                    crate::i18n::tf("任意应用按 {keys} 收图进收件箱", &[("keys", self.global_capture_label())])
                } else if capture {
                    crate::i18n::t("已关闭，仍可在软件内直接粘贴导入").to_string()
                } else {
                    String::new()
                };
                if !description.is_empty() {
                    item = item.child(div().text_size(px(11.5))
                        .text_color(s.text3)
                        .child(description));
                }
            }
        }
        if let Some(line) = conflict_line {
            item = item.child(line);
        }
        if let Some(line) = self.render_recording_error_line(s, row.spec.id) {
            item = item.child(line);
        }
        item
    }

    pub(super) fn render_settings_shortcuts(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let platform = caps();
        let query = self.window_controls.shortcut_query.clone();
        let has_query = !query.trim().is_empty();
        let has_custom = !self.settings.shortcut_overrides.is_empty();

        // 1. 顶部查找条：白色卡片内联搜索图标 + 实时过滤输入框 + 清除 + 全部恢复默认。
        let mut search_bar = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(40.))
            .px(px(11.))
            .gap(px(8.))
            .rounded(px(10.))
            .bg(s.control_bg)
            .shadow(s.group_shadow.clone())
            .items_center()
            .child(icon_el(IconName::Search, 14., s.text3))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&self.window_controls.shortcut_search).appearance(false)),
            );
        if has_query {
            let clear_hover = self.hover_value("set:shortcuts:clear");
            search_bar = search_bar.child(
                div()
                    .id("set:shortcuts:clear")
                    .w(px(20.))
                    .h(px(20.))
                    .rounded(px(5.))
                    .bg(crate::palette::alpha_mul(s.hover, clear_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::X,
                        12.,
                        crate::palette::mix(s.text3, s.text_strong, clear_hover),
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:shortcuts:clear", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.window_controls.shortcut_query.clear();
                        this.window_controls
                            .shortcut_search
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    })),
            );
        }
        let reset_all_hover = self.hover_value("set:shortcuts:reset-all");
        let reset_all = button_shell(
            &s,
            "set:shortcuts:reset-all",
            SettingsButtonKind::Secondary,
            reset_all_hover,
            has_custom,
        )
        .child(crate::i18n::t("全部恢复默认"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:shortcuts:reset-all", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .when(has_custom, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.reset_all_shortcuts(cx);
            }))
        });
        let top_bar = h_flex()
            .items_center()
            .gap(px(8.))
            .child(search_bar)
            .child(reset_all);

        let mut content = v_flex().gap(px(SECTION_GAP)).child(top_bar);

        // 3. 声明式快捷键分组卡片（直接复用唯一 keymap 生效表）。
        let groups = keymap::filtered_rows(
            &query,
            self.shortcut_override_map(),
            platform,
        );
        if groups.is_empty() {
            content = content.child(
                group_surface(&s)
                    .px(px(18.))
                    .py(px(32.))
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(crate::i18n::t("没有找到匹配的快捷键")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(s.text3)
                            .child(crate::i18n::t(
                                "试试搜「归档」「标签」「侧栏」或按键名，按 Esc 清空搜索。",
                            )),
                    ),
            );
        } else {
            for (group, rows) in groups {
                let rendered: Vec<Div> = rows
                    .iter()
                    .map(|row| self.render_shortcut_row(&s, row, platform, cx))
                    .collect();
                content = content.child(section(group.title(), &s, rendered));
                if group == keymap::ShortcutGroupId::System
                    && let Some(reason) = crate::hotkey::unavailable_reason()
                {
                    content = content.child(muted_note(&s, crate::i18n::t(reason)));
                }
            }
        }

        content.child(muted_note(
            &s,
            crate::i18n::t("点击右侧键帽即可改键，按 Esc 取消 · 输入框聚焦时不会抢占单键快捷键"),
        ))
    }
}
