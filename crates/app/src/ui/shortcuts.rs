//! 「?」键盘快捷键速查浮层：声明式 `CommandSpec` 表、搜索过滤与渲染。
//!
//! 视觉沿用设置弹窗的容器语言（同款圆角 / 阴影 / 边框 / 遮罩），
//! 双列分组 + 键帽；搜索按「操作名 + 按键」实时过滤，无匹配时显示空态。
//! 跨平台键帽文案经 `platform::caps()` 统一渲染，不在此文件内写 `target_os` 分支。

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::palette::{alpha_mul, inner_border_radius};
use crate::platform::{caps, PlatformCaps};
use crate::ui::widgets::icon_el;
use crate::ui::widgets::popup_shadow;
use crate::{AppSpace, AppView};

/// 一个键帽。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    /// 平台主修饰键：Windows/Linux 显示 Ctrl，macOS 显示 ⌘。
    Mod,
    Shift,
    /// 删除键：macOS 显示 ⌫，Windows/Linux 显示 Del。
    Delete,
    /// 普通字符键（字母、符号、方向键等）。
    Char(&'static str),
}

/// 分组归属：决定是否打「当前空间」标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceTag {
    All,
    Clips,
    Gallery,
}

/// 快捷键分组标识。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShortcutGroupId {
    Workflow,
    View,
    Reader,
    Gallery,
}

impl ShortcutGroupId {
    pub(crate) const ALL: &'static [Self] = &[
        Self::Workflow,
        Self::View,
        Self::Reader,
        Self::Gallery,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Workflow => crate::i18n::t("高频整理流"),
            Self::View => crate::i18n::t("视图与面板"),
            Self::Reader => crate::i18n::t("剪藏阅读区"),
            Self::Gallery => crate::i18n::t("图像与预览"),
        }
    }

    pub(crate) const fn space(self) -> SpaceTag {
        match self {
            Self::Workflow | Self::View => SpaceTag::All,
            Self::Reader => SpaceTag::Clips,
            Self::Gallery => SpaceTag::Gallery,
        }
    }
}

/// 声明式命令规格：单表定义全部快捷键命令的稳定 ID、分组、展示名与主/备键序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommandSpec {
    pub id: &'static str,
    pub group: ShortcutGroupId,
    pub label: &'static str,
    pub keys: &'static [Key],
    pub alt: &'static [Key],
}

const fn k(c: &'static str) -> Key {
    Key::Char(c)
}

const fn cmd(
    id: &'static str,
    group: ShortcutGroupId,
    label: &'static str,
    keys: &'static [Key],
    alt: &'static [Key],
) -> CommandSpec {
    CommandSpec {
        id,
        group,
        label,
        keys,
        alt,
    }
}

/// 全部声明式快捷键命令（与 `handle_key` 的实际绑定保持一致）。
pub(crate) const COMMANDS: &[CommandSpec] = &[
    // 高频整理流
    cmd("nav.step", ShortcutGroupId::Workflow, "上下 / 左右切换条目", &[k("↑"), k("↓"), k("J"), k("K")], &[k("←"), k("→")]),
    cmd("item.tag", ShortcutGroupId::Workflow, "快速打标签", &[k("T")], &[]),
    cmd("item.folder", ShortcutGroupId::Workflow, "归入文件夹", &[k("M")], &[]),
    cmd("item.archive", ShortcutGroupId::Workflow, "归档 / 取消归档", &[k("E")], &[]),
    cmd("item.trash", ShortcutGroupId::Workflow, "移入回收站", &[Key::Delete], &[]),
    // 视图与面板
    cmd("space.switch", ShortcutGroupId::View, "切到剪藏 / 图像", &[Key::Mod, k("1")], &[Key::Mod, k("2")]),
    cmd("panel.sidebar", ShortcutGroupId::View, "收起 / 展开侧栏", &[Key::Mod, k("\\")], &[]),
    cmd("panel.inspector", ShortcutGroupId::View, "开关右侧检查器", &[Key::Mod, k("I")], &[]),
    cmd("search.focus", ShortcutGroupId::View, "聚焦顶部搜索", &[Key::Mod, k("F")], &[]),
    cmd("search.panel", ShortcutGroupId::View, "全局搜索（标题与正文）", &[Key::Mod, k("K")], &[]),
    cmd("settings.open", ShortcutGroupId::View, "打开设置", &[Key::Mod, k(",")], &[]),
    cmd("shortcuts.open", ShortcutGroupId::View, "打开本快捷键速查", &[k("?")], &[]),
    // 剪藏阅读区
    cmd("reader.focus", ShortcutGroupId::Reader, "专注全宽阅读", &[Key::Mod, Key::Shift, k("F")], &[]),
    cmd("reader.find", ShortcutGroupId::Reader, "页内查找（正文，Enter / ⇧Enter 跳命中）", &[Key::Mod, k("F")], &[]),
    cmd("reader.annotations", ShortcutGroupId::Reader, "展开 / 收起划词批注栏", &[Key::Mod, Key::Shift, k("H")], &[]),
    cmd("reader.share", ShortcutGroupId::Reader, "分享 / 导出到 Quiet", &[Key::Shift, k("E")], &[]),
    cmd("reader.open_source", ShortcutGroupId::Reader, "打开原网页", &[k("O")], &[]),
    cmd("reader.font_size", ShortcutGroupId::Reader, "调整正文字号 / 重置", &[Key::Mod, k("+")], &[Key::Mod, k("0")]),
    cmd("reader.undo_highlight", ShortcutGroupId::Reader, "撤销 / 重做划词标注", &[Key::Mod, k("Z")], &[Key::Mod, Key::Shift, k("Z")]),
    // 图像与预览
    cmd("gallery.quicklook", ShortcutGroupId::Gallery, "空格快看（短按定住 / 长按松手关闭）", &[k("Space")], &[]),
    cmd("gallery.open_detail", ShortcutGroupId::Gallery, "进入详情（也可双击卡片）", &[k("Enter")], &[]),
    cmd("detail.back", ShortcutGroupId::Gallery, "详情内返回图库", &[k("Esc")], &[]),
    cmd("detail.step", ShortcutGroupId::Gallery, "详情内切换上一张 / 下一张", &[k("←"), k("→")], &[]),
    cmd("detail.fit", ShortcutGroupId::Gallery, "详情内适应窗口 / 实际大小", &[Key::Mod, k("0")], &[]),
    cmd("detail.inspector", ShortcutGroupId::Gallery, "详情内开关右侧检查器", &[Key::Mod, k("I")], &[]),
    cmd("gallery.zoom", ShortcutGroupId::Gallery, "图像卡片缩放 / 重置", &[Key::Mod, k("+")], &[Key::Mod, k("0")]),
    cmd("gallery.paste", ShortcutGroupId::Gallery, "粘贴剪贴板图片或链接", &[Key::Mod, k("V")], &[]),
    cmd("nav.history", ShortcutGroupId::Gallery, "历史后退 / 前进", &[Key::Mod, k("[")], &[Key::Mod, k("]")]),
];

/// 按平台能力快照渲染单个键帽文字。
pub(crate) fn key_label_for_caps(key: Key, platform: PlatformCaps) -> &'static str {
    match key {
        Key::Mod => platform.mod_key_cap,
        Key::Shift => "Shift",
        Key::Delete => platform.delete_key_cap,
        Key::Char(c) => c,
    }
}

/// 键帽文字：平台主修饰键按平台显示。
pub(crate) fn key_label(key: Key, mac: bool) -> &'static str {
    key_label_for_caps(key, PlatformCaps::for_platform(mac, !mac))
}

/// 组合键提示文案（按显式平台能力渲染）：macOS「⌘C」/ 其他「Ctrl+C」。
pub(crate) fn combo_label_for_caps(key: &str, platform: PlatformCaps) -> String {
    format!("{}{key}", platform.mod_key_prefix)
}

/// 组合键提示文案（菜单行、弹窗角标等）：macOS「⌘C」/ 其他「Ctrl+C」。
pub(crate) fn combo_label(key: &str, mac: bool) -> String {
    combo_label_for_caps(key, PlatformCaps::for_platform(mac, !mac))
}

/// 当前平台的组合键提示文案。
pub(crate) fn current_combo_label(key: &str) -> String {
    combo_label_for_caps(key, caps())
}

/// Alt/Option + Shift + 字母的组合提示：macOS「⌥⇧S」/ 其他「Alt+Shift+S」。
pub(crate) fn alt_shift_label(key: &str) -> String {
    if caps().is_macos {
        format!("⌥⇧{key}")
    } else {
        format!("Alt+Shift+{key}")
    }
}

/// 删除键提示文案：macOS「⌫」/ 其他「Del」。
pub(crate) fn delete_label(mac: bool) -> &'static str {
    PlatformCaps::for_platform(mac, !mac).delete_key_cap
}

/// 当前平台的删除键提示文案。
pub(crate) fn current_delete_label() -> &'static str {
    caps().delete_key_cap
}

/// 行是否命中搜索词：操作名与按键（含备用键）都不区分大小写地包含即可。
pub(crate) fn item_matches(item: &CommandSpec, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    if item.label.to_lowercase().contains(&query)
        || crate::i18n::t(item.label).to_lowercase().contains(&query)
    {
        return true;
    }
    let mut keys = String::new();
    for key in item.keys.iter().chain(item.alt.iter()) {
        keys.push_str(key_label(*key, false));
        keys.push(' ');
        keys.push_str(key_label(*key, true));
        keys.push(' ');
        if let Key::Char(c) = key {
            keys.push_str(c);
            keys.push(' ');
        }
    }
    keys.to_lowercase().contains(&query)
}

/// 过滤后的分组（只保留有命中的分组与行）；空查询返回全部。
pub(crate) fn filtered_groups(
    query: &str,
) -> Vec<(ShortcutGroupId, Vec<&'static CommandSpec>)> {
    ShortcutGroupId::ALL
        .iter()
        .copied()
        .filter_map(|group| {
            let items: Vec<&'static CommandSpec> = COMMANDS
                .iter()
                .filter(|item| item.group == group && item_matches(item, query))
                .collect();
            if items.is_empty() {
                None
            } else {
                Some((group, items))
            }
        })
        .collect()
}

/// 分组是否属于当前空间（用于「当前空间」标）。
pub(crate) fn is_current_space(tag: SpaceTag, space: AppSpace) -> bool {
    match tag {
        SpaceTag::All => false,
        SpaceTag::Clips => space == AppSpace::Clips,
        SpaceTag::Gallery => space == AppSpace::Gallery,
    }
}

impl AppView {
    pub(crate) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_controls.shortcuts_open = true;
        self.window_controls.shortcut_query.clear();
        // 速查卡是模态：打开时先收起同一层的菜单/选择器，避免叠层。
        self.navigation.popup = None;
        self.navigation.context_menu = None;
        self.interaction.tag_picker_open = false;
        self.interaction.folder_picker_open = false;
        self.window_controls.shortcut_search
            .update(cx, |state, cx| state.set_value("", window, cx));
        // 从设置页入口打开时焦点可能悬空：先把焦点交给列表，
        // 保证 Esc 立刻可用（搜索框仍可点击聚焦）。
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.window_controls.shortcuts_open {
            return;
        }
        self.window_controls.shortcuts_open = false;
        self.window_controls.shortcut_query.clear();
        // 浮层关闭后把焦点交还列表，单键快捷键立刻恢复可用。
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    fn sc_kbd(&self, key: Key) -> Div {
        let p = self.palette;
        div()
            .min_w(px(22.))
            .h(px(22.))
            .px(px(6.))
            .rounded(px(6.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.border)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text)
            .child(key_label_for_caps(key, caps()))
    }

    fn sc_keys_row(&self, item: &CommandSpec) -> Div {
        let p = self.palette;
        let mut row = h_flex().items_center().gap(px(4.)).flex_shrink_0();
        for key in item.keys {
            row = row.child(self.sc_kbd(*key));
        }
        if !item.alt.is_empty() {
            row = row.child(
                div()
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child("/"),
            );
            for key in item.alt {
                row = row.child(self.sc_kbd(*key));
            }
        }
        row
    }

    fn sc_row(&self, item: &'static CommandSpec) -> Div {
        let p = self.palette;
        let label = h_flex().items_center().child(
            div()
                .text_size(px(12.5))
                .text_color(p.text_secondary)
                .child(crate::i18n::t(item.label)),
        );
        h_flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(8.))
            .child(label)
            .child(self.sc_keys_row(item))
    }

    fn sc_group_cell(
        &self,
        group: ShortcutGroupId,
        items: &[&'static CommandSpec],
    ) -> Div {
        let p = self.palette;
        let mut title = h_flex()
            .items_center()
            .justify_between()
            .px(px(6.))
            .pb(px(4.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_tertiary)
                    .child(group.title()),
            );
        if is_current_space(group.space(), self.space) {
            title = title.child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(p.accent_soft)
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.accent)
                    .child(crate::i18n::t("当前空间")),
            );
        }
        let mut cell = v_flex().flex_1().min_w(px(0.)).gap(px(4.)).child(title);
        for item in items {
            cell = cell.child(self.sc_row(item));
        }
        cell
    }

    fn sc_body(
        &self,
        groups: Vec<(ShortcutGroupId, Vec<&'static CommandSpec>)>,
    ) -> AnyElement {
        let p = self.palette;
        if groups.is_empty() {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(crate::i18n::t("没有找到匹配的快捷键")),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("试试搜「归档」「标签」「侧栏」或按键名，按 Esc 清空搜索。")),
                )
                .into_any_element();
        }
        let mut rows = v_flex().gap(px(16.));
        for pair in groups.chunks(2) {
            let mut row = h_flex().items_start().gap(px(24.));
            row = row.child(self.sc_group_cell(pair[0].0, &pair[0].1));
            if pair.len() > 1 {
                row = row.child(self.sc_group_cell(pair[1].0, &pair[1].1));
            } else {
                row = row.child(div().flex_1());
            }
            rows = rows.child(row);
        }
        v_flex()
            .id("sc:body-scroll")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(20.))
            .py(px(16.))
            .child(rows)
            .into_any_element()
    }

    fn sc_header(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let close_hover = self.hover_value("sc:close");
        let space_hint = match self.space {
            AppSpace::Clips => crate::i18n::t("当前在「剪藏」空间"),
            AppSpace::Gallery => crate::i18n::t("当前在「图像」空间"),
        };
        let search_box = h_flex()
            .w(px(196.))
            .h(px(30.))
            .px(px(9.))
            .rounded(px(8.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.border)
            .items_center()
            .child(Input::new(&self.window_controls.shortcut_search).appearance(false));
        let close_btn = div()
            .id("sc:close")
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .bg(alpha_mul(p.hover, close_hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(IconName::X, 14., p.text_secondary))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("sc:close", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_shortcuts(window, cx);
            }));
        h_flex()
            .px(px(20.))
            .pt(px(16.))
            .pb(px(12.))
            .border_b_1()
            .border_color(p.divider)
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                h_flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(crate::i18n::t("键盘快捷键")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child(space_hint),
                    ),
            )
            .child(h_flex().items_center().gap(px(8.)).child(search_box).child(close_btn))
    }

    fn sc_footer(&self) -> Div {
        let p = self.palette;
        h_flex()
            .px(px(20.))
            .py(px(11.))
            .border_t_1()
            .border_color(p.divider)
            .bg(p.subtle)
            .rounded_b(px(inner_border_radius(crate::palette::RADIUS_DIALOG, 1.0)))
            .items_center()
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("输入框聚焦时不会抢占单键快捷键 · 按 Esc 关闭")),
            )
    }

    pub(crate) fn render_shortcuts_overlay(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.window_controls.shortcuts_open {
            return None;
        }
        let p = self.palette;
        let groups = filtered_groups(&self.window_controls.shortcut_query);
        let header = self.sc_header(cx);
        let body = self.sc_body(groups);
        let footer = self.sc_footer();
        let card = v_flex()
            .relative()
            .w(px(680.0f32.min((self.viewport_w - 32.0).max(320.0))))
            // 640 恰好容下两行分组（6 / 5 行）加页眉页脚，不出现半截行；
            // 窗口更矮时退回内部滚动。
            .h(px(640.0f32.min((self.viewport_h - 32.0).max(320.0))))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);
        Some(
            crate::ui::shared::modal_shell::frame()
                // 搜索框拿到焦点后，按键沿焦点链上浮到这一层：
                // Esc 先清空搜索词，再按一次关闭浮层（与列表态同一套规则）。
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key != "escape" {
                        return;
                    }
                    // 必须吞掉这次 Esc：否则清空搜索词后事件继续冒泡到根 handle_key，
                    // 根 handler 看到空词会立刻把浮层关掉（一次 Esc 直接关窗）。
                    cx.stop_propagation();
                    // 以输入框实际文本为准，别被尚未同步的镜像字段骗到。
                    let typed = this.window_controls.shortcut_search.read(cx).value().to_string();
                    if typed.trim().is_empty() {
                        this.close_shortcuts(window, cx);
                    } else {
                        this.window_controls.shortcut_query.clear();
                        this.window_controls.shortcut_search
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    }
                }))
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_shortcuts(window, cx);
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(hsla(0., 0., 0.04, 0.48)))
                .child(
                    crate::ui::shared::modal_shell::centered()
                        .child(card),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    // 注意：这里不能 `use super::*`，否则会把 `gpui_kit::*` 里的 GPUI 测试宏
    // 带进来遮住 Rust 自带的 `#[test]`（展开会无限递归）。只导入纯数据部分。
    use std::collections::HashSet;

    use super::{
        combo_label, delete_label, filtered_groups, is_current_space, key_label,
        key_label_for_caps, CommandSpec, Key, ShortcutGroupId, SpaceTag, COMMANDS,
    };
    use crate::platform::PlatformCaps;
    use crate::AppSpace;

    #[test]
    fn command_table_has_unique_ids_and_covers_all_groups() {
        let mut ids = HashSet::new();
        for cmd in COMMANDS {
            assert!(!cmd.id.is_empty());
            assert!(ids.insert(cmd.id), "重复命令 id: {}", cmd.id);
        }
        for &group in ShortcutGroupId::ALL {
            assert!(COMMANDS.iter().any(|cmd| cmd.group == group));
        }
    }

    #[test]
    fn empty_query_returns_every_group_and_item() {
        let groups = filtered_groups("");
        assert_eq!(groups.len(), ShortcutGroupId::ALL.len());
        let total: usize = groups.iter().map(|(_, items)| items.len()).sum();
        assert_eq!(total, COMMANDS.len());
    }

    #[test]
    fn whitespace_query_behaves_like_empty() {
        assert_eq!(filtered_groups("   ").len(), ShortcutGroupId::ALL.len());
    }

    #[test]
    fn filters_by_action_label() {
        let groups = filtered_groups("归档");
        assert_eq!(groups.len(), 1);
        assert!(groups[0].1.iter().any(|i| i.label.contains("归档")));
    }

    #[test]
    fn filters_by_key_name() {
        let groups = filtered_groups("shift");
        let labels: Vec<&str> = groups
            .iter()
            .flat_map(|(_, items)| items.iter().map(|i| i.label))
            .collect();
        assert!(labels.contains(&"分享 / 导出到 Quiet"));
        assert!(labels.contains(&"专注全宽阅读"));
    }

    #[test]
    fn filters_are_case_insensitive() {
        let lower = filtered_groups("j");
        let upper = filtered_groups("J");
        assert_eq!(lower.len(), upper.len());
        assert!(!lower.is_empty());
    }

    #[test]
    fn unknown_query_yields_empty_state() {
        assert!(filtered_groups("语音转文字").is_empty());
    }

    #[test]
    fn platform_modifier_label_switches() {
        assert_eq!(key_label(Key::Mod, false), "Ctrl");
        assert_eq!(key_label(Key::Mod, true), "⌘");
        assert_eq!(key_label(Key::Shift, false), "Shift");
        assert_eq!(key_label(Key::Delete, false), "Del");
        assert_eq!(key_label(Key::Delete, true), "⌫");
        assert_eq!(key_label(Key::Char("E"), true), "E");
        assert_eq!(
            key_label_for_caps(Key::Mod, PlatformCaps::for_platform(true, false)),
            "⌘"
        );
        assert_eq!(
            key_label_for_caps(Key::Mod, PlatformCaps::for_platform(false, true)),
            "Ctrl"
        );
    }

    #[test]
    fn trash_shortcut_row_uses_platform_delete_label() {
        let item = COMMANDS
            .iter()
            .find(|i| i.label == "移入回收站")
            .expect("移入回收站行");
        assert_eq!(item.keys, &[Key::Delete]);
        assert_eq!(key_label(item.keys[0], true), "⌫");
        assert_eq!(key_label(item.keys[0], false), "Del");
    }

    #[test]
    fn combo_and_delete_hints_follow_platform() {
        assert_eq!(combo_label("C", true), "⌘C");
        assert_eq!(combo_label("C", false), "Ctrl+C");
        assert_eq!(combo_label(",", true), "⌘,");
        assert_eq!(combo_label(",", false), "Ctrl+,");
        assert_eq!(delete_label(true), "⌫");
        assert_eq!(delete_label(false), "Del");
    }

    #[test]
    fn current_space_tag_matches_only_its_space() {
        assert!(is_current_space(SpaceTag::Clips, AppSpace::Clips));
        assert!(!is_current_space(SpaceTag::Clips, AppSpace::Gallery));
        assert!(is_current_space(SpaceTag::Gallery, AppSpace::Gallery));
        assert!(!is_current_space(SpaceTag::All, AppSpace::Gallery));
    }

    #[test]
    fn unified_archive_and_share_keys_are_documented() {
        let find = |id: &str| -> &'static CommandSpec {
            COMMANDS.iter().find(|c| c.id == id).expect(id)
        };
        assert_eq!(find("item.archive").keys, &[Key::Char("E")]);
        assert_eq!(find("reader.share").keys, &[Key::Shift, Key::Char("E")]);
        assert_eq!(find("item.tag").keys, &[Key::Char("T")]);
        assert_eq!(find("item.folder").keys, &[Key::Char("M")]);
    }

    #[test]
    fn open_source_is_described_as_web_page_under_clips_reader() {
        let item = COMMANDS
            .iter()
            .find(|i| i.group == ShortcutGroupId::Reader && i.keys == [Key::Char("O")])
            .expect("打开原网页行");
        assert_eq!(item.label, "打开原网页");
        assert!(COMMANDS.iter().all(|i| i.label != "打开原文件或原网页"));
    }
}
