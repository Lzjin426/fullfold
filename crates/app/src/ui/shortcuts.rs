//! 「?」键盘快捷键速查浮层：数据、搜索过滤与渲染。
//!
//! 视觉沿用设置弹窗的容器语言（同款圆角 / 阴影 / 边框 / 遮罩），
//! 双列分组 + 键帽；搜索按「操作名 + 按键」实时过滤，无匹配时显示空态。
//! 纯数据与过滤逻辑集中在本文件顶部，便于单测；渲染在文件后半段。

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::palette::alpha_mul;
use crate::ui::widgets::icon_el;
use crate::ui::widgets::popup_shadow;
use crate::{AppSpace, AppView};

/// 一个键帽。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    /// 平台主修饰键：Windows/Linux 显示 Ctrl，macOS 显示 ⌘。
    Mod,
    Shift,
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

/// 行尾小徽章：本批新增 / 本批统一的防冲突键。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Badge {
    New,
    Unified,
}

pub(crate) struct ShortcutItem {
    pub label: &'static str,
    pub keys: &'static [Key],
    pub alt: &'static [Key],
    pub badge: Option<Badge>,
}

pub(crate) struct ShortcutGroup {
    pub title: &'static str,
    pub space: SpaceTag,
    pub items: &'static [ShortcutItem],
}

const fn k(c: &'static str) -> Key {
    Key::Char(c)
}

/// 全部快捷键（与 `handle_key` 的实际绑定保持一致）。
pub(crate) const GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: "高频整理流",
        space: SpaceTag::All,
        items: &[
            ShortcutItem {
                label: "上下 / 左右切换条目",
                keys: &[k("↑"), k("↓"), k("J"), k("K")],
                alt: &[],
                badge: Some(Badge::New),
            },
            ShortcutItem {
                label: "快速打标签",
                keys: &[k("T")],
                alt: &[],
                badge: Some(Badge::New),
            },
            ShortcutItem {
                label: "归入文件夹",
                keys: &[k("M")],
                alt: &[],
                badge: Some(Badge::New),
            },
            ShortcutItem {
                label: "归档 / 取消归档",
                keys: &[k("E")],
                alt: &[],
                badge: Some(Badge::Unified),
            },
            ShortcutItem {
                label: "切换星标",
                keys: &[k("F")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "移入回收站",
                keys: &[k("Del")],
                alt: &[],
                badge: None,
            },
        ],
    },
    ShortcutGroup {
        title: "视图与面板",
        space: SpaceTag::All,
        items: &[
            ShortcutItem {
                label: "切到剪藏 / 图库",
                keys: &[Key::Mod, k("1")],
                alt: &[Key::Mod, k("2")],
                badge: None,
            },
            ShortcutItem {
                label: "收起 / 展开侧栏",
                keys: &[Key::Mod, k("\\")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "开关右侧检查器",
                keys: &[Key::Mod, k("I")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "聚焦顶部搜索",
                keys: &[Key::Mod, k("F")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "打开设置",
                keys: &[Key::Mod, k(",")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "打开本快捷键速查",
                keys: &[k("?")],
                alt: &[],
                badge: Some(Badge::New),
            },
        ],
    },
    ShortcutGroup {
        title: "剪藏阅读区",
        space: SpaceTag::Clips,
        items: &[
            ShortcutItem {
                label: "专注全宽阅读",
                keys: &[Key::Mod, Key::Shift, k("F")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "展开 / 收起划词批注栏",
                keys: &[Key::Mod, Key::Shift, k("H")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "分享 / 导出到 Quiet",
                keys: &[Key::Shift, k("E")],
                alt: &[],
                badge: Some(Badge::Unified),
            },
            ShortcutItem {
                label: "调整正文字号 / 重置",
                keys: &[Key::Mod, k("+")],
                alt: &[Key::Mod, k("0")],
                badge: None,
            },
            ShortcutItem {
                label: "撤销 / 重做划词标注",
                keys: &[Key::Mod, k("Z")],
                alt: &[],
                badge: None,
            },
        ],
    },
    ShortcutGroup {
        title: "图库与预览",
        space: SpaceTag::Gallery,
        items: &[
            ShortcutItem {
                label: "空格大图预览 / 关闭",
                keys: &[k("Space")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "打开原文件或原网页",
                keys: &[k("O")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "调整卡片缩放 / 重置",
                keys: &[Key::Mod, k("+")],
                alt: &[Key::Mod, k("0")],
                badge: None,
            },
            ShortcutItem {
                label: "粘贴剪贴板图片或链接",
                keys: &[Key::Mod, k("V")],
                alt: &[],
                badge: None,
            },
            ShortcutItem {
                label: "历史后退 / 前进",
                keys: &[Key::Mod, k("[")],
                alt: &[Key::Mod, k("]")],
                badge: None,
            },
        ],
    },
];

/// 键帽文字：平台主修饰键按平台显示。
pub(crate) fn key_label(key: Key, mac: bool) -> &'static str {
    match key {
        Key::Mod => {
            if mac {
                "⌘"
            } else {
                "Ctrl"
            }
        }
        Key::Shift => "Shift",
        Key::Char(c) => c,
    }
}

/// 行是否命中搜索词：操作名与按键（含备用键）都不区分大小写地包含即可。
pub(crate) fn item_matches(item: &ShortcutItem, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    if item.label.to_lowercase().contains(&query) {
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
) -> Vec<(&'static ShortcutGroup, Vec<&'static ShortcutItem>)> {
    GROUPS
        .iter()
        .filter_map(|group| {
            let items: Vec<&'static ShortcutItem> = group
                .items
                .iter()
                .filter(|item| item_matches(item, query))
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
        self.shortcuts_open = true;
        self.shortcut_query.clear();
        // 速查卡是模态：打开时先收起同一层的菜单/选择器，避免叠层。
        self.popup = None;
        self.context_menu = None;
        self.tag_picker_open = false;
        self.folder_picker_open = false;
        self.shortcut_search
            .update(cx, |state, cx| state.set_value("", window, cx));
        // 从设置页入口打开时焦点可能悬空：先把焦点交给列表，
        // 保证 Esc 立刻可用（搜索框仍可点击聚焦）。
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shortcuts_open {
            return;
        }
        self.shortcuts_open = false;
        self.shortcut_query.clear();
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
            .child(key_label(key, cfg!(target_os = "macos")))
    }

    fn sc_keys_row(&self, item: &ShortcutItem) -> Div {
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

    fn sc_badge(&self, badge: Badge) -> Div {
        let p = self.palette;
        match badge {
            Badge::New => div()
                .ml(px(6.))
                .px(px(5.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(p.accent_soft)
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.accent)
                .child("新增"),
            Badge::Unified => div()
                .ml(px(6.))
                .px(px(5.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(hsla(0., 0.72, 0.52, 0.12))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.danger)
                .child("统一"),
        }
    }

    fn sc_row(&self, item: &'static ShortcutItem) -> Div {
        let p = self.palette;
        let mut label = h_flex().items_center().child(
            div()
                .text_size(px(12.5))
                .text_color(p.text_secondary)
                .child(item.label),
        );
        if let Some(badge) = item.badge {
            label = label.child(self.sc_badge(badge));
        }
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
        group: &'static ShortcutGroup,
        items: &[&'static ShortcutItem],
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
                    .child(group.title),
            );
        if is_current_space(group.space, self.space) {
            title = title.child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(999.))
                    .bg(p.accent_soft)
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.accent)
                    .child("当前空间"),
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
        groups: Vec<(&'static ShortcutGroup, Vec<&'static ShortcutItem>)>,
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
                        .child("没有找到匹配的快捷键"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_tertiary)
                        .child("试试搜「归档」「标签」「侧栏」或按键名，按 Esc 清空搜索。"),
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
            AppSpace::Clips => "当前在「剪藏」空间",
            AppSpace::Gallery => "当前在「图库」空间",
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
            .child(Input::new(&self.shortcut_search).appearance(false));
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
                            .child("键盘快捷键"),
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
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child("输入框聚焦时不会抢占单键快捷键 · 按 Esc 关闭"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child("标蓝为本批新增 · 标红为本批统一防冲突"),
            )
    }

    pub(crate) fn render_shortcuts_overlay(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.shortcuts_open {
            return None;
        }
        let p = self.palette;
        let groups = filtered_groups(&self.shortcut_query);
        let header = self.sc_header(cx);
        let body = self.sc_body(groups);
        let footer = self.sc_footer();
        let card = v_flex()
            .relative()
            .w(px(680.0f32.min((self.viewport_w - 32.0).max(320.0))))
            .h(px(600.0f32.min((self.viewport_h - 32.0).max(320.0))))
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
            div()
                .absolute()
                .inset_0()
                .occlude()
                // 搜索框拿到焦点后，按键沿焦点链上浮到这一层：
                // Esc 先清空搜索词，再按一次关闭浮层（与列表态同一套规则）。
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key != "escape" {
                        return;
                    }
                    if this.shortcut_query.trim().is_empty() {
                        this.close_shortcuts(window, cx);
                    } else {
                        this.shortcut_query.clear();
                        this.shortcut_search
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
                .child(div().absolute().inset_0().bg(hsla(0., 0., 0.04, 0.48)))
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(card),
                ),
        )
    }
}


#[cfg(test)]
mod tests {
    // 注意：这里不能 `use super::*`，否则会把 `gpui_kit::*` 里的 GPUI 测试宏
    // 带进来遮住 Rust 自带的 `#[test]`（展开会无限递归）。只导入纯数据部分。
    use super::{
        filtered_groups, is_current_space, key_label, Key, ShortcutItem, SpaceTag, GROUPS,
    };
    use crate::AppSpace;

    #[test]
    fn empty_query_returns_every_group_and_item() {
        let groups = filtered_groups("");
        assert_eq!(groups.len(), GROUPS.len());
        let total: usize = groups.iter().map(|(_, items)| items.len()).sum();
        let expected: usize = GROUPS.iter().map(|g| g.items.len()).sum();
        assert_eq!(total, expected);
    }

    #[test]
    fn whitespace_query_behaves_like_empty() {
        assert_eq!(filtered_groups("   ").len(), GROUPS.len());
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
        assert_eq!(key_label(Key::Char("E"), true), "E");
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
        let mut archive: Option<&ShortcutItem> = None;
        let mut share: Option<&ShortcutItem> = None;
        let mut tag: Option<&ShortcutItem> = None;
        let mut folder: Option<&ShortcutItem> = None;
        for group in GROUPS {
            for item in group.items {
                match item.label {
                    "归档 / 取消归档" => archive = Some(item),
                    "分享 / 导出到 Quiet" => share = Some(item),
                    "快速打标签" => tag = Some(item),
                    "归入文件夹" => folder = Some(item),
                    _ => {}
                }
            }
        }
        assert_eq!(archive.expect("归档行").keys, &[Key::Char("E")]);
        assert_eq!(
            share.expect("分享行").keys,
            &[Key::Shift, Key::Char("E")]
        );
        assert_eq!(tag.expect("标签行").keys, &[Key::Char("T")]);
        assert_eq!(folder.expect("文件夹行").keys, &[Key::Char("M")]);
    }
}
