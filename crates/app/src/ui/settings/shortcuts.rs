//! 设置 → 快捷键：复用 `keymap::COMMANDS` 唯一真相源渲染分组键帽、实时过滤搜索、
//! 点按录制改键 + 冲突替换 + 单项/全部恢复默认，并支持全局热键开关。

use gpui_kit::component::input::Input;

use super::rows::*;
use super::*;
use crate::keymap::{self, Chord, EffectiveRow, PendingConflict};
use crate::palette::alpha_mul;
use crate::platform::{caps, PlatformCaps};

/// 全局热键提示是否需要警示色：支持全局热键的平台且已开启但注册失败（被占用）。
pub(super) fn wins_hotkey_warning(
    supports_global_hotkey: bool,
    registered_ok: bool,
    enabled: bool,
) -> bool {
    supports_global_hotkey && enabled && !registered_ok
}

/// 全局热键分组在搜索过滤时是否命中（空查询始终展示）。
fn global_hotkey_matches_query(query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} mod alt v ctrl cmd command option ⌘ ⌥ ⌃ ⇧ 全局热键 全局快捷粘贴 global hotkey paste",
        crate::i18n::t("全局热键"),
        crate::i18n::t("全局快捷粘贴"),
    )
    .to_lowercase();
    hay.contains(&q)
}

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
        let editable = row.spec.editable;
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
                .child(keycaps_row(s, &row.chord, platform, !editable));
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
                .child(crate::i18n::t("重置"))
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
        let key_area = self.shortcut_key_area(s, row, platform, cx);
        let mut item = v_flex()
            .min_h(px(36.))
            .px(px(12.))
            .py(px(6.))
            .gap(px(2.))
            .child(
                h_flex()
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
                    .child(key_area),
            );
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

        // 1. 顶部栏：左侧通用说明，右侧实时过滤输入框 + 全部恢复默认。
        let top_hint = crate::i18n::t("点击右侧键帽改键，支持按名称或按键筛选");
        let mut search_bar = input_shell(&s, ControlWidth::Wide)
            .w(px(208.))
            .child(icon_el(IconName::Search, 13.5, s.text3))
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
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(s.text2)
                    .child(top_hint),
            )
            .child(search_bar)
            .child(reset_all);

        let mut content = v_flex().gap(px(SECTION_GAP)).child(top_bar);

        // 2. 全局热键：Windows / macOS 等支持系统级全局热键的平台显示；键帽可录制改键。
        let show_global = platform.supports_global_hotkey && global_hotkey_matches_query(&query);
        if show_global {
            let on = self.settings.global_capture_hotkey;
            let ok = self.interaction.capture_hotkey_ok;
            let warn = wins_hotkey_warning(platform.supports_global_hotkey, ok, on);
            let keys = self.global_capture_label();
            let desc = if !ok {
                crate::i18n::tf(
                    "{keys} 已被占用，请关闭占用它的应用或换一组按键",
                    &[("keys", keys.clone())],
                )
            } else if on {
                crate::i18n::tf(
                    "任意应用按 {keys} 收图进收件箱",
                    &[("keys", keys.clone())],
                )
            } else {
                crate::i18n::t("已关闭，仍可在软件内直接粘贴导入").to_string()
            };
            let info = if warn {
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("全局快捷粘贴")),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .text_color(warn_text(&s))
                            .child(desc),
                    )
            } else {
                row_info(&s, crate::i18n::t("全局快捷粘贴"), Some(desc))
            };
            let global_row = keymap::find_command("global.capture").map(|spec| EffectiveRow {
                spec,
                chord: keymap::effective_chord_with(
                    spec.id,
                    &self.settings.shortcut_overrides,
                )
                .unwrap_or_else(|| keymap::default_chord(spec)),
                custom: keymap::is_customized(
                    spec.id,
                    &self.settings.shortcut_overrides,
                ),
            });
            let global_pending = self
                .window_controls
                .shortcut_conflict
                .clone()
                .filter(|c| c.command_id == "global.capture");
            let key_area = global_row.as_ref().map(|row| {
                (
                    row.clone(),
                    self.shortcut_key_area(&s, row, platform, cx),
                )
            });
            let conflict_line = global_pending
                .as_ref()
                .map(|c| self.render_conflict_line(&s, c, cx));
            let error_line = self.render_recording_error_line(&s, "global.capture");
            let mut ctl = h_flex().items_center().gap(px(10.)).flex_shrink_0();
            if let Some((_, area)) = key_area {
                ctl = ctl.child(area);
            }
            ctl = ctl.child(ink_switch(&s, on));
            let hotkey_row = setting_row_clickable_custom(
                &s,
                "set:shortcuts:global-hotkey",
                info,
                ctl,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:shortcuts:global-hotkey", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let next = !this.settings.global_capture_hotkey;
                this.settings.global_capture_hotkey = next;
                this.save_preferences();
                if let Some(chord) = keymap::effective_chord_with(
                    "global.capture",
                    &this.settings.shortcut_overrides,
                ) {
                    crate::hotkey::reconfigure(next, &chord.to_wire());
                }
                this.show_notice(crate::i18n::t("全局快捷粘贴设置已保存").into());
                cx.notify();
            }));
            let mut wrapper = v_flex();
            if let Some(line) = conflict_line.or(error_line) {
                wrapper = wrapper.child(hotkey_row).child(div().px(px(12.)).pb(px(6.)).child(line));
            } else {
                wrapper = wrapper.child(hotkey_row);
            }
            content = content.child(section(
                crate::i18n::t("全局热键"),
                &s,
                vec![wrapper],
            ));
        }

        // 3. 声明式快捷键分组卡片（直接复用唯一 keymap 生效表）。
        let groups = keymap::filtered_rows(
            &query,
            self.shortcut_override_map(),
            platform,
        );
        if groups.is_empty() && !show_global {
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
            }
        }

        content.child(muted_note(
            &s,
            crate::i18n::t("点击右侧键帽即可改键，按 Esc 取消 · 输入框聚焦时不会抢占单键快捷键"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{global_hotkey_matches_query, wins_hotkey_warning};

    #[test]
    fn conflict_warning_only_when_enabled_and_failed_on_supported_platform() {
        assert!(wins_hotkey_warning(true, false, true));
        assert!(!wins_hotkey_warning(true, true, true));
        assert!(!wins_hotkey_warning(true, false, false));
        assert!(!wins_hotkey_warning(false, false, true));
    }

    #[test]
    fn global_hotkey_query_filter_matches_empty_and_keywords() {
        assert!(global_hotkey_matches_query(""));
        assert!(global_hotkey_matches_query("  "));
        assert!(global_hotkey_matches_query("ctrl"));
        assert!(global_hotkey_matches_query("⌘"));
        assert!(global_hotkey_matches_query("⌥"));
        assert!(global_hotkey_matches_query("cmd"));
        assert!(global_hotkey_matches_query("粘贴"));
        assert!(!global_hotkey_matches_query("语音转文字"));
    }
}
