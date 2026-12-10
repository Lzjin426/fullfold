//! 全软件共享的右键菜单 / 内容区弹层组件与菜单模型。
//!
//! 结构约定（冻结）：
//! - 菜单按「块」组织，块与块之间画一条分隔线，块内不画线；
//! - 空块直接跳过，首尾绝不出现分隔线；
//! - 行、分组标题、分隔线、文件夹列表一律 `flex_shrink_0`，空间吃紧时压内容不压行高；
//! - 短菜单绝不挂滚动：`max_h + overflow_y_scrollbar` 在 gpui-component 的
//!   `Scrollable` 下会撑到最大高度留白，只有预估内容高度超过可用高度时才挂。

use crate::api::ItemKind;
use crate::palette::{Palette, alpha_mul};
use crate::ui::metrics::{self, menu as m};
use crate::ui::widgets::{icon_el, popup_shadow, sep};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 菜单宿主：提供 hover 动画状态（`AppView` 实现，测试可用假宿主）。
pub(crate) trait MenuHost: 'static {
    fn set_menu_hover(&mut self, key: &str, value: f32);
}

impl MenuHost for crate::AppView {
    fn set_menu_hover(&mut self, key: &str, value: f32) {
        self.set_hover_target(key, value);
    }
}

// ---------- 菜单行 / 标题 / 分隔线 ----------

/// 标准菜单行：图标 + 主文案 + 可选快捷键；危险操作整行使用 danger 色。
pub(crate) fn menu_item<V: MenuHost>(
    key: &str,
    icon: IconName,
    label: impl Into<String>,
    shortcut: Option<&str>,
    danger: bool,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let item = menu_item_base(key, icon, label, danger, p, hover, cx);
    item.children(shortcut.map(|sc| {
        div()
            .flex_shrink_0()
            .text_size(px(m::SHORTCUT_FONT))
            .text_color(p.text_tertiary)
            .child(sc.to_string())
    }))
}

/// 带勾选标记的菜单行（右侧对勾），用于开关型菜单项。
pub(crate) fn menu_item_checked<V: MenuHost>(
    key: &str,
    icon: IconName,
    label: impl Into<String>,
    checked: bool,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    menu_item_base(key, icon, label, false, p, hover, cx).when(checked, |d| {
        d.child(icon_el(IconName::Check, 13., p.accent))
    })
}

/// 无图标的单选行（排序方式等），右侧显示当前选中对勾。
pub(crate) fn menu_choice_item<V: MenuHost>(
    key: &str,
    label: impl Into<String>,
    checked: bool,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let key_s = key.to_string();
    h_flex()
        .id(key_s.clone())
        .flex_shrink_0()
        .h(px(m::ROW_H))
        .px(px(m::ROW_PAD_X))
        .rounded(px(m::ROW_RADIUS))
        .bg(alpha_mul(p.hover, hover))
        .items_center()
        .justify_between()
        .cursor_pointer()
        .text_size(px(m::FONT))
        .text_color(if checked { p.text } else { p.text_secondary })
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        )
        .when(checked, |d| {
            d.child(icon_el(IconName::Check, 13., p.accent))
        })
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_menu_hover(&key_s, if *h { 1. } else { 0. });
            cx.notify();
        }))
}

fn menu_item_base<V: MenuHost>(
    key: &str,
    icon: IconName,
    label: impl Into<String>,
    danger: bool,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let fg = if danger { p.danger } else { p.text };
    let icon_fg = if danger { p.danger } else { p.text_secondary };
    let bg = if danger {
        alpha_mul(p.danger, 0.12 * hover)
    } else {
        alpha_mul(p.hover, hover)
    };
    let key_s = key.to_string();
    h_flex()
        .id(key_s.clone())
        .flex_shrink_0()
        .h(px(m::ROW_H))
        .px(px(m::ROW_PAD_X))
        .gap(px(metrics::SPACE_8))
        .rounded(px(m::ROW_RADIUS))
        .bg(bg)
        .items_center()
        .cursor_pointer()
        .child(icon_el(icon, m::ICON, icon_fg))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(m::FONT))
                .text_color(fg)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        )
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_menu_hover(&key_s, if *h { 1. } else { 0. });
            cx.notify();
        }))
}

/// 分组标题：11px 弱文字，固定 20px 行高，不参与压缩。
pub(crate) fn menu_section(label: impl Into<String>, p: &Palette) -> Div {
    div()
        .flex_shrink_0()
        .h(px(m::SECTION_H))
        .px(px(m::ROW_PAD_X))
        .flex()
        .items_center()
        .text_size(px(m::SECTION_FONT))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_tertiary)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(label.into())
}

/// 分组分隔块：上下各 3px 留白 + 1px 细线，固定 7px 高。
pub(crate) fn menu_sep(p: &Palette) -> Div {
    div().flex_shrink_0().py(px(m::SEP_PAD_Y)).child(sep(p))
}

// ---------- 文件夹快捷列表 ----------

/// 文件夹列表的自然高度（不含外层内边距）。
pub(crate) fn folder_list_natural_height(rows: usize) -> f32 {
    if rows == 0 {
        0.0
    } else {
        rows as f32 * m::FOLDER_ROW_H + (rows - 1) as f32 * m::FOLDER_ROW_GAP
    }
}

/// 文件夹列表何时切换为固定高度滚动：超过 5 行才挂，返回 134。
pub(crate) fn folder_list_scroll_height(rows: usize) -> Option<f32> {
    (rows > m::FOLDER_MAX_ROWS).then_some(m::FOLDER_LIST_H)
}

/// 文件夹快捷列表：≤5 项直接平铺（不挂滚动，1 个文件夹只占 26px）；
/// >5 项固定 134px 高并滚动。返回列表元素与其在菜单里的预估高度。
pub(crate) fn menu_folder_list(id: &'static str, rows: Vec<AnyElement>) -> (AnyElement, f32) {
    let row_count = rows.len();
    let mut list = v_flex().id(id).flex_shrink_0().gap(px(m::FOLDER_ROW_GAP));
    for row in rows {
        list = list.child(row);
    }
    match folder_list_scroll_height(row_count) {
        Some(h) => {
            let scroll = list
                .h(px(h))
                .overflow_y_scrollbar()
                .id(SharedString::from(format!("{id}-scroll")));
            (scroll.into_any_element(), h)
        }
        None => (
            list.into_any_element(),
            folder_list_natural_height(row_count),
        ),
    }
}

// ---------- 菜单面板 ----------

struct MenuBlock {
    children: Vec<AnyElement>,
    heights: Vec<f32>,
}

/// 菜单面板：统一外壳 + 分块渲染 + 只在内容超高时限高滚动。
pub(crate) struct MenuPanel {
    id: &'static str,
    width: f32,
    max_height: Option<f32>,
    blocks: Vec<MenuBlock>,
}

pub(crate) fn menu_panel(id: &'static str, width: f32) -> MenuPanel {
    MenuPanel {
        id,
        width,
        max_height: None,
        blocks: Vec::new(),
    }
}

/// 弹层需要滚动时，内层滚动视口的高度：外壳限高减去上下内边距，
/// 保证外壳自身的底部圆角、边框与阴影永远不被矩形视口裁掉。
pub(crate) fn menu_scroll_viewport(max_height: f32) -> f32 {
    (max_height - m::PANEL_PAD * 2.0).max(m::ROW_H)
}

impl MenuPanel {
    /// 可用高度：只有预估内容超过它才会挂 `max_h + overflow_y_scrollbar`。
    pub(crate) fn set_max_height(&mut self, max_height: Option<f32>) {
        self.max_height = max_height;
    }

    /// 开始一个新块；相邻非空块之间会渲染一条分隔线。
    pub(crate) fn block(&mut self) {
        self.blocks.push(MenuBlock {
            children: Vec::new(),
            heights: Vec::new(),
        });
    }

    /// 追加一个子元素，并登记它的预估高度。
    pub(crate) fn push(&mut self, child: impl IntoElement, height: f32) {
        if self.blocks.is_empty() {
            self.block();
        }
        let block = self.blocks.last_mut().unwrap();
        block.children.push(child.into_any_element());
        block.heights.push(height);
    }

    /// 面板预估总高：上下内边距 + 所有子元素 + 相邻间距 + 块间分隔线。
    pub(crate) fn est_height(&self) -> f32 {
        let mut children_h = 0.0f32;
        let mut children_n = 0usize;
        let mut first = true;
        for block in self.blocks.iter().filter(|b| !b.children.is_empty()) {
            if !first {
                children_h += m::SEP_H;
                children_n += 1;
            }
            children_h += block.heights.iter().sum::<f32>();
            children_n += block.children.len();
            first = false;
        }
        if children_n == 0 {
            return m::PANEL_PAD * 2.0;
        }
        m::PANEL_PAD * 2.0 + children_h + m::ITEM_GAP * (children_n as f32 - 1.0)
    }

    pub(crate) fn render(mut self, p: &Palette) -> AnyElement {
        let lens: Vec<usize> = self.blocks.iter().map(|b| b.children.len()).collect();
        let est = self.est_height();
        // 外壳始终保留完整圆角 / 边框 / 阴影；只有内容确实超高时才把「内容」
        // 放进内层滚动视口。若直接给面板挂 `max_h + overflow_y_scrollbar`，
        // Scrollable 会用矩形视口裁掉面板自身的底边圆角与阴影，弹层底部被切平。
        let mut panel = v_flex()
            .id(self.id)
            .w(px(self.width))
            .p(px(m::PANEL_PAD))
            .rounded(px(m::PANEL_RADIUS))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        let mut body = v_flex().gap(px(m::ITEM_GAP));
        for slot in panel_slots(&lens) {
            match slot {
                PanelSlot::Sep => body = body.child(menu_sep(p)),
                PanelSlot::Block(ix) => {
                    for child in std::mem::take(&mut self.blocks[ix].children) {
                        body = body.child(child);
                    }
                }
            }
        }

        // 短菜单绝不挂滚动：Scrollable 的 `size_full` 外壳会把面板撑到
        // 最大高度，菜单底部就会出现一大片空白。
        match self.max_height {
            Some(max) if est > max + 0.5 => {
                let viewport = menu_scroll_viewport(max);
                panel = panel.max_h(px(max)).child(
                    body.max_h(px(viewport))
                        .overflow_y_scrollbar()
                        .id(SharedString::from(format!("{}-scroll", self.id))),
                );
            }
            _ => panel = panel.child(body),
        }
        panel.into_any_element()
    }
}

/// 面板槽位：块与块之间插入一条分隔线，空块跳过。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelSlot {
    Sep,
    Block(usize),
}

pub(crate) fn panel_slots(block_lens: &[usize]) -> Vec<PanelSlot> {
    let mut out = Vec::new();
    let mut first = true;
    for (ix, len) in block_lens.iter().enumerate() {
        if *len == 0 {
            continue;
        }
        if !first {
            out.push(PanelSlot::Sep);
        }
        out.push(PanelSlot::Block(ix));
        first = false;
    }
    out
}

// ---------- 列表与换行估算 ----------

/// 列表自然高度（不含外层内边距）。
pub(crate) fn list_natural_height(rows: usize, row_h: f32, gap: f32) -> f32 {
    if rows == 0 {
        0.0
    } else {
        rows as f32 * row_h + (rows - 1) as f32 * gap
    }
}

/// 粗略估算一段文字宽度：CJK 按 1em，ASCII 按 0.55em。
pub(crate) fn est_text_width(text: &str, font: f32) -> f32 {
    text.chars()
        .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
        .sum::<f32>()
        * font
}

/// 估算 flex-wrap 元素排布后的总高度（用于判断弹层是否需要限高滚动）。
pub(crate) fn wrapped_height(
    widths: impl IntoIterator<Item = f32>,
    avail_w: f32,
    item_h: f32,
    gap_x: f32,
    gap_y: f32,
) -> f32 {
    let mut lines = 0usize;
    let mut x = 0.0f32;
    for w in widths {
        if lines == 0 {
            lines = 1;
            x = w;
        } else if x + gap_x + w > avail_w + 0.01 {
            lines += 1;
            x = w;
        } else {
            x += gap_x + w;
        }
    }
    if lines == 0 {
        0.0
    } else {
        lines as f32 * item_h + (lines - 1) as f32 * gap_y
    }
}

// ---------- 右键菜单模型（纯逻辑，可单测） ----------

/// 右键选中集合的统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectionSummary {
    pub total: usize,
    pub images: usize,
    pub videos: usize,
    pub articles: usize,
}

/// 右键菜单的语义条目；渲染层负责换成图标、快捷键与点击行为。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuEntry {
    Open(ItemKind),
    OpenUrl,
    QuietExport(String),
    MediaExport(String),
    Copy(String),
    CopyUrl,
    Reveal,
    OpenExternal,
    FolderPicker(String),
    Restore,
    Trash(String),
    Purge,
    NewSubfolder,
    RenameFolder,
    MoveToRoot,
    DeleteFolder,
    DeleteTag,
    EmptyTrash,
}

/// 打开类菜单项文案：文章打开阅读、视频播放、图片预览。
pub(crate) fn open_label(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Article => "打开阅读",
        ItemKind::Video => "播放视频",
        ItemKind::Image => "预览大图",
    }
}

fn quiet_export_label(total: usize) -> String {
    if total > 1 {
        format!("导出 {total} 项到 Quiet…")
    } else {
        "导出到 Quiet…".into()
    }
}

fn copy_label(sel: &SelectionSummary) -> String {
    if sel.total > 1 {
        format!("复制 {} 个文件路径", sel.total)
    } else if sel.articles == 1 {
        "复制正文".into()
    } else if sel.videos == 1 {
        "复制视频".into()
    } else {
        "复制原图".into()
    }
}

/// 导出媒体文案：基于整个选中集合判断，报出准确图片张数 / 视频个数。
///
/// - 纯图片：`导出原图…` / `导出 N 张原图…`
/// - 纯视频：`导出视频…` / `导出 N 个视频…`
/// - 图视混合：`导出 N 张原图 + M 个视频…`
/// - 集合里没有图片和视频（纯文章）时不显示。
pub(crate) fn media_export_label(sel: &SelectionSummary) -> Option<String> {
    match (sel.images, sel.videos) {
        (0, 0) => None,
        (images, 0) => Some(if sel.total == 1 {
            "导出原图…".into()
        } else {
            format!("导出 {images} 张原图…")
        }),
        (0, videos) => Some(if sel.total == 1 {
            "导出视频…".into()
        } else {
            format!("导出 {videos} 个视频…")
        }),
        (images, videos) => Some(format!("导出 {images} 张原图 + {videos} 个视频…")),
    }
}

fn folder_picker_label(total: usize) -> String {
    if total > 1 {
        "将选中项归入文件夹".into()
    } else {
        "归入文件夹".into()
    }
}

fn trash_label(total: usize) -> String {
    if total > 1 {
        format!("移入回收站 ({total})")
    } else {
        "移入回收站".into()
    }
}

/// 条目右键菜单的冻结分栏顺序：
/// ① 打开 → ② 跳回原网页 → ③ 导出/分享 ｜ ④ 复制 → ⑤ 系统定位 ｜
/// ⑥ 整理 ｜ ⑦ 危险操作（永远最底部）。
///
/// 空组保留为空 Vec，由 `panel_slots` 在渲染时跳过，绝不画线。
pub(crate) fn item_menu_plan(
    sel: &SelectionSummary,
    primary: Option<ItemKind>,
    primary_url: Option<&str>,
    in_trash: bool,
    has_folders: bool,
) -> Vec<Vec<MenuEntry>> {
    let single = sel.total == 1;

    // ① 打开 → ② 跳回原网页 → ③ 导出 / 分享
    let mut open = Vec::new();
    if single {
        if let Some(kind) = primary {
            open.push(MenuEntry::Open(kind));
        }
        if primary_url.is_some() {
            open.push(MenuEntry::OpenUrl);
        }
    }
    if !in_trash {
        open.push(MenuEntry::QuietExport(quiet_export_label(sel.total)));
    }
    if let Some(label) = media_export_label(sel) {
        open.push(MenuEntry::MediaExport(label));
    }

    // ④ 复制 → ⑤ 系统定位
    let mut copy = vec![MenuEntry::Copy(copy_label(sel))];
    if single && primary_url.is_some() {
        copy.push(MenuEntry::CopyUrl);
    }
    if single {
        copy.push(MenuEntry::Reveal);
        copy.push(MenuEntry::OpenExternal);
    }

    // ⑥ 整理
    let mut organize = Vec::new();
    if in_trash {
        organize.push(MenuEntry::Restore);
    } else if has_folders {
        organize.push(MenuEntry::FolderPicker(folder_picker_label(sel.total)));
    }

    // ⑦ 危险操作
    let danger = if in_trash {
        vec![MenuEntry::Purge]
    } else {
        vec![MenuEntry::Trash(trash_label(sel.total))]
    };

    vec![open, copy, organize, danger]
}

/// 文件夹右键菜单：整理操作一组，删除单独一组并用 danger 色。
pub(crate) fn folder_menu_plan(is_child: bool) -> Vec<Vec<MenuEntry>> {
    let mut actions = vec![MenuEntry::NewSubfolder, MenuEntry::RenameFolder];
    if is_child {
        actions.push(MenuEntry::MoveToRoot);
    }
    vec![actions, vec![MenuEntry::DeleteFolder]]
}

pub(crate) fn tag_menu_plan() -> Vec<Vec<MenuEntry>> {
    vec![vec![MenuEntry::DeleteTag]]
}

pub(crate) fn trash_nav_menu_plan() -> Vec<Vec<MenuEntry>> {
    vec![vec![MenuEntry::EmptyTrash]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::metrics::menu as m;

    fn summary(total: usize, images: usize, videos: usize, articles: usize) -> SelectionSummary {
        SelectionSummary {
            total,
            images,
            videos,
            articles,
        }
    }

    fn labels(plan: &[Vec<MenuEntry>]) -> Vec<String> {
        plan.iter()
            .flatten()
            .map(|entry| match entry {
                MenuEntry::Open(kind) => open_label(*kind).to_string(),
                MenuEntry::OpenUrl => "跳回原网页".into(),
                MenuEntry::QuietExport(label) | MenuEntry::MediaExport(label) => label.clone(),
                MenuEntry::Copy(label) => label.clone(),
                MenuEntry::CopyUrl => "复制原网页链接".into(),
                MenuEntry::Reveal => "在访达中显示".into(),
                MenuEntry::OpenExternal => "用默认应用打开".into(),
                MenuEntry::FolderPicker(label) => label.clone(),
                MenuEntry::Restore => "恢复到图库".into(),
                MenuEntry::Trash(label) => label.clone(),
                MenuEntry::Purge => "彻底删除…".into(),
                MenuEntry::NewSubfolder => "新建子文件夹…".into(),
                MenuEntry::RenameFolder => "重命名…".into(),
                MenuEntry::MoveToRoot => "移至根目录".into(),
                MenuEntry::DeleteFolder => "删除文件夹…".into(),
                MenuEntry::DeleteTag => "删除标签…".into(),
                MenuEntry::EmptyTrash => "清空回收站…".into(),
            })
            .collect()
    }

    #[::core::prelude::v1::test]
    fn folder_list_is_flat_until_five_rows_then_fixed_134() {
        for rows in 0..=m::FOLDER_MAX_ROWS {
            assert_eq!(
                folder_list_scroll_height(rows),
                None,
                "{rows} 行属于短列表，不该挂滚动容器"
            );
        }
        assert_eq!(folder_list_scroll_height(6), Some(134.0));
        assert_eq!(folder_list_scroll_height(50), Some(134.0));
        assert_eq!(
            m::FOLDER_LIST_H,
            5.0 * m::FOLDER_ROW_H + 4.0 * m::FOLDER_ROW_GAP
        );
        assert_eq!(folder_list_natural_height(1), 26.0, "1 个文件夹只占 26px");
        assert_eq!(folder_list_natural_height(5), 134.0);
    }

    #[::core::prelude::v1::test]
    fn single_video_menu_uses_video_wording() {
        let plan = item_menu_plan(
            &summary(1, 0, 1, 0),
            Some(ItemKind::Video),
            None,
            false,
            false,
        );
        assert_eq!(
            labels(&plan),
            vec![
                "播放视频",
                "导出到 Quiet…",
                "导出视频…",
                "复制视频",
                "在访达中显示",
                "用默认应用打开",
                "移入回收站"
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn mixed_multi_select_menu_is_independent_of_primary_card() {
        let sel = summary(3, 2, 0, 1);
        let primary_article = item_menu_plan(&sel, Some(ItemKind::Article), None, false, true);
        let primary_image = item_menu_plan(&sel, Some(ItemKind::Image), None, false, true);
        assert_eq!(
            primary_article, primary_image,
            "右键落在文章或图片上，菜单项必须完全一致"
        );
        assert_eq!(
            labels(&primary_article),
            vec![
                "导出 3 项到 Quiet…",
                "导出 2 张原图…",
                "复制 3 个文件路径",
                "将选中项归入文件夹",
                "移入回收站 (3)",
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn media_export_counts_images_only_across_the_whole_selection() {
        let sel = summary(4, 2, 1, 1);
        assert_eq!(
            media_export_label(&sel).as_deref(),
            Some("导出 2 张原图 + 1 个视频…"),
            "混合选择要同时报出准确图片张数与视频个数"
        );
        assert_eq!(
            media_export_label(&summary(2, 1, 0, 1)).as_deref(),
            Some("导出 1 张原图…")
        );
        assert_eq!(
            media_export_label(&summary(2, 0, 0, 2)),
            None,
            "纯文章不显示导出媒体"
        );
    }

    #[::core::prelude::v1::test]
    fn item_menu_follows_frozen_section_order() {
        let plan = item_menu_plan(
            &summary(1, 1, 0, 0),
            Some(ItemKind::Image),
            Some("https://example.com/a"),
            false,
            true,
        );
        assert_eq!(
            labels(&plan),
            vec![
                "预览大图",
                "跳回原网页",
                "导出到 Quiet…",
                "导出原图…",
                "复制原图",
                "复制原网页链接",
                "在访达中显示",
                "用默认应用打开",
                "归入文件夹",
                "移入回收站",
            ]
        );
        assert_eq!(plan.len(), 4, "四块：打开/导出、复制/定位、整理、危险");
    }

    #[::core::prelude::v1::test]
    fn danger_actions_are_last_in_every_menu() {
        let item = item_menu_plan(
            &summary(1, 1, 0, 0),
            Some(ItemKind::Image),
            None,
            false,
            false,
        );
        assert_eq!(
            item.last().unwrap(),
            &vec![MenuEntry::Trash("移入回收站".into())]
        );
        let trash_item = item_menu_plan(
            &summary(1, 1, 0, 0),
            Some(ItemKind::Image),
            None,
            true,
            false,
        );
        assert_eq!(trash_item.last().unwrap(), &vec![MenuEntry::Purge]);
        assert_eq!(
            folder_menu_plan(true).last().unwrap(),
            &vec![MenuEntry::DeleteFolder]
        );
        assert_eq!(tag_menu_plan().last().unwrap(), &vec![MenuEntry::DeleteTag]);
        assert_eq!(
            trash_nav_menu_plan().last().unwrap(),
            &vec![MenuEntry::EmptyTrash]
        );
    }

    #[::core::prelude::v1::test]
    fn empty_organize_block_does_not_draw_an_extra_separator() {
        let plan = item_menu_plan(
            &summary(1, 1, 0, 0),
            Some(ItemKind::Image),
            None,
            false,
            false,
        );
        let lens: Vec<usize> = plan.iter().map(Vec::len).collect();
        assert_eq!(lens, vec![3, 3, 0, 1], "没有文件夹时整理组为空");
        assert_eq!(
            panel_slots(&lens),
            vec![
                PanelSlot::Block(0),
                PanelSlot::Sep,
                PanelSlot::Block(1),
                PanelSlot::Sep,
                PanelSlot::Block(3),
            ],
            "空整理组只跳过，不额外画线，危险操作前仍只有一条分隔线"
        );
    }

    #[::core::prelude::v1::test]
    fn panel_slots_skip_empty_blocks_and_never_draw_edge_or_duplicate_separators() {
        assert_eq!(
            panel_slots(&[2, 0, 1]),
            vec![PanelSlot::Block(0), PanelSlot::Sep, PanelSlot::Block(2),],
            "空块跳过，只保留一条分隔线"
        );
        assert_eq!(
            panel_slots(&[0, 3]),
            vec![PanelSlot::Block(1)],
            "首块为空不画线"
        );
        assert_eq!(
            panel_slots(&[3, 0]),
            vec![PanelSlot::Block(0)],
            "尾块为空不画线"
        );
        assert_eq!(panel_slots(&[0, 0]), Vec::new());
        let slots = panel_slots(&[1, 1, 1, 1]);
        assert_eq!(slots.first(), Some(&PanelSlot::Block(0)));
        assert_eq!(slots.last(), Some(&PanelSlot::Block(3)));
        assert_eq!(slots.iter().filter(|s| **s == PanelSlot::Sep).count(), 3);
        assert!(
            !slots
                .windows(2)
                .any(|w| w == [PanelSlot::Sep, PanelSlot::Sep])
        );
    }

    #[::core::prelude::v1::test]
    fn scroll_shell_keeps_padding_outside_the_viewport() {
        // 内层滚动视口必须给外壳上下内边距让位，否则底部圆角/阴影仍会被裁平。
        assert_eq!(menu_scroll_viewport(520.0), 508.0);
        assert_eq!(menu_scroll_viewport(14.0), m::ROW_H);
        assert_eq!(menu_scroll_viewport(12.0 + 2.0 * m::ROW_H), 2.0 * m::ROW_H);
    }

    #[::core::prelude::v1::test]
    fn menu_height_counts_padding_gaps_and_separators() {
        let mut panel = menu_panel("test-menu", m::WIDTH);
        panel.block();
        panel.push(div(), m::ROW_H);
        panel.push(div(), m::ROW_H);
        panel.block();
        panel.block();
        panel.push(div(), m::ROW_H);
        // 12 上下内边距 + 3 行 ×30 + 1 条分隔线 ×7 + 4 个子元素之间的 3 条行距 ×2
        assert_eq!(panel.est_height(), 12.0 + 90.0 + 7.0 + 6.0);
    }

    #[::core::prelude::v1::test]
    fn short_lists_report_natural_height() {
        assert_eq!(list_natural_height(0, 26.0, 1.0), 0.0);
        assert_eq!(list_natural_height(1, 26.0, 1.0), 26.0);
        assert_eq!(list_natural_height(5, 26.0, 1.0), 134.0);
        assert_eq!(
            wrapped_height([100.0, 100.0, 100.0], 250.0, 24.0, 5.0, 5.0),
            53.0,
            "第三枚换行：两行 24 + 5 行距"
        );
    }
}
