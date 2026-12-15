//! 设置 → 快捷键：复用唯一 `ui::shortcuts::COMMANDS` 表渲染分组键帽、
//! 实时过滤搜索框与（仅支持平台显示的）全局捕获热键开关。

use gpui_kit::component::input::Input;

use super::rows::*;
use super::*;
use crate::platform::{caps, PlatformCaps};
use crate::ui::shortcuts::{
    filtered_groups, is_current_space, key_label_for_caps, CommandSpec, Key, ShortcutGroupId,
};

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
        "{} {} {} ctrl alt v",
        crate::i18n::t("全局热键"),
        crate::i18n::t("全局快捷粘贴"),
        "全局热键 全局快捷粘贴 global hotkey paste"
    )
    .to_lowercase();
    hay.contains(&q)
}

fn keycap(s: &SettingsStyle, key: Key, platform: PlatformCaps) -> Div {
    div()
        .min_w(px(22.))
        .h(px(22.))
        .px(px(6.))
        .rounded(px(5.5))
        .bg(s.control_bg)
        .border_1()
        .border_color(s.border_soft)
        .shadow(s.seg_thumb_shadow.clone())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.text_strong)
        .child(key_label_for_caps(key, platform))
}

fn shortcut_keys_row(s: &SettingsStyle, item: &CommandSpec, platform: PlatformCaps) -> Div {
    let mut row = h_flex().items_center().gap(px(4.)).flex_shrink_0();
    for key in item.keys {
        row = row.child(keycap(s, *key, platform));
    }
    if !item.alt.is_empty() {
        row = row.child(
            div()
                .px(px(2.))
                .text_size(px(11.))
                .text_color(s.text3)
                .child("/"),
        );
        for key in item.alt {
            row = row.child(keycap(s, *key, platform));
        }
    }
    row
}

fn shortcut_item_row(s: &SettingsStyle, item: &CommandSpec, platform: PlatformCaps) -> Div {
    h_flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .min_h(px(36.))
        .px(px(12.))
        .py(px(6.))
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
                .child(crate::i18n::t(item.label)),
        )
        .child(shortcut_keys_row(s, item, platform))
}

fn group_header(group: ShortcutGroupId, current_space: AppSpace, s: &SettingsStyle) -> Div {
    let mut header = h_flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(group_label(group.title(), s));
    if is_current_space(group.space(), current_space) {
        header = header.child(
            div()
                .px(px(7.))
                .py(px(1.5))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(s.hover)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text2)
                .child(crate::i18n::t("当前空间")),
        );
    }
    header
}

impl AppView {
    pub(super) fn render_settings_shortcuts(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let platform = caps();
        let query = self.window_controls.shortcut_query.clone();
        let has_query = !query.trim().is_empty();

        // 1. 顶部栏：左侧当前空间提示，右侧实时过滤输入框（Wide 236px / 高 30px / 圆角 7.5px）
        let space_hint = match self.space {
            AppSpace::Clips => crate::i18n::t("当前在「剪藏」空间"),
            AppSpace::Gallery => crate::i18n::t("当前在「图像」空间"),
        };
        let mut search_bar = input_shell(&s, ControlWidth::Wide)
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
        let top_bar = h_flex()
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
                    .text_size(px(12.))
                    .text_color(s.text2)
                    .child(space_hint),
            )
            .child(search_bar);

        let mut content = v_flex().gap(px(SECTION_GAP)).child(top_bar);

        // 2. 全局热键：仅在支持系统级全局热键的平台显示，macOS 不显示灰废开关。
        let show_global =
            platform.supports_global_hotkey && global_hotkey_matches_query(&query);
        if show_global {
            let on = self.settings.global_capture_hotkey;
            let ok = self.interaction.capture_hotkey_ok;
            let warn = wins_hotkey_warning(platform.supports_global_hotkey, ok, on);
            let desc = if !ok {
                crate::i18n::t("Ctrl+Alt+V 已被占用，关闭占用应用后重启恢复").to_string()
            } else if on {
                crate::i18n::t("任意应用按 Ctrl+Alt+V 收图进收件箱").to_string()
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
            let hotkey_row = setting_row_clickable_custom(
                &s,
                "set:shortcuts:global-hotkey",
                info,
                ink_switch(&s, on),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.settings.global_capture_hotkey = !this.settings.global_capture_hotkey;
                this.save_preferences();
                this.show_notice(crate::i18n::t("全局快捷粘贴设置已保存，下次启动生效").into());
                cx.notify();
            }));
            content = content.child(section(
                crate::i18n::t("全局热键"),
                &s,
                vec![div().child(hotkey_row)],
            ));
        }

        // 3. 声明式快捷键分组卡片（直接复用唯一 COMMANDS 表）
        let groups = filtered_groups(&query);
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
            for (group, items) in groups {
                let rows = items
                    .into_iter()
                    .map(|item| shortcut_item_row(&s, item, platform))
                    .collect();
                content = content.child(section_with_header(
                    group_header(group, self.space, &s),
                    &s,
                    rows,
                ));
            }
        }

        content.child(muted_note(
            &s,
            crate::i18n::t("输入框聚焦时不会抢占单键快捷键 · 按 Esc 关闭"),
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
        assert!(global_hotkey_matches_query("粘贴"));
        assert!(!global_hotkey_matches_query("语音转文字"));
    }
}
