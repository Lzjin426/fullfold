//! 全软件共享的右键菜单 / 内容区弹层组件与菜单模型。
//!
//! 结构约定（冻结）：
//! - 菜单按「块」组织，块与块之间画一条分隔线，块内不画线；
//! - 空块直接跳过，首尾绝不出现分隔线；
//! - 行、分组标题、分隔线、文件夹列表一律 `flex_shrink_0`，空间吃紧时压内容不压行高；
//! - 短菜单绝不挂滚动：`max_h + overflow_y_scrollbar` 在 gpui-component 的
//!   `Scrollable` 下会撑到最大高度留白，只有预估内容高度超过可用高度时才挂。

use crate::api::ItemKind;
use crate::palette::{Palette, alpha_mul, menu_surface, mix};
use crate::ui::metrics::menu as m;
use crate::ui::widgets::{icon_el, obsidian_icon, popup_shadow, sep};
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
    let icon_fg = if danger {
        p.danger
    } else {
        mix(p.text_secondary, p.accent, hover)
    };
    menu_item_with_icon(
        key,
        icon_el(icon, m::ICON, icon_fg).into_any_element(),
        label,
        shortcut,
        danger,
        p,
        hover,
        cx,
    )
}

/// 带树形层级的菜单行（文件夹树）：子级整行内容（图标+文字）每级右移 16px，
/// 左侧按祖先层级画 1px 极浅引导线；hover/焦点/圆角与普通菜单行同源。
pub(crate) fn menu_item_tree<V: MenuHost>(
    key: &str,
    icon: IconName,
    label: impl Into<String>,
    depth: usize,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let icon_fg = mix(p.text_secondary, p.accent, hover);
    menu_item_base_indented(
        key,
        icon_el(icon, m::ICON, icon_fg).into_any_element(),
        label,
        false,
        p,
        hover,
        cx,
        depth,
    )
}

/// 自定义图标菜单行（实况动效标识等共享菜单壳，几何/悬停/焦点与 `menu_item` 同源）。
pub(crate) fn menu_item_with_icon<V: MenuHost>(
    key: &str,
    icon: AnyElement,
    label: impl Into<String>,
    shortcut: Option<&str>,
    danger: bool,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let item = menu_item_base(key, icon, label, danger, p, hover, cx);
    menu_item_shortcut(item, shortcut, p)
}

/// 无图标文字菜单行（倍率选择等短菜单）：主文案 + 可选快捷键，复用同一行高与焦点语义。
pub(crate) fn menu_text_item<V: MenuHost>(
    key: &str,
    label: impl Into<String>,
    shortcut: Option<&str>,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let key_s = key.to_string();
    let fg = mix(p.text, p.accent, hover);
    let bg = alpha_mul(p.accent_soft, hover);
    let item = h_flex()
        .id(key_s.clone())
        .flex_shrink_0()
        .h(px(m::ROW_H))
        .px(px(m::ROW_PAD_X))
        .rounded(px(m::ROW_RADIUS))
        .bg(bg)
        .items_center()
        .cursor_pointer()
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
        .focusable()
        .tab_index(0)
        .focus_visible(move |s| s.bg(alpha_mul(p.accent_soft, 0.9)))
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_menu_hover(&key_s, if *h { 1. } else { 0. });
            cx.notify();
        }));
    menu_item_shortcut(item, shortcut, p)
}

fn menu_item_shortcut(item: Stateful<Div>, shortcut: Option<&str>, p: &Palette) -> Stateful<Div> {
    item.children(shortcut.map(|sc| {
        div()
            .flex_shrink_0()
            .ml(px(m::ICON_GAP))
            .text_size(px(m::SHORTCUT_FONT))
            .text_color(p.text_tertiary)
            .child(sc.to_string())
    }))
}

/// 按钮下拉锚定纯几何：取触发钮本帧真实矩形，经 `overlay_pos::place` 贴边定位/翻侧/回拉。
pub(crate) fn button_menu_position(
    bounds: Bounds<Pixels>,
    panel_size: Size<Pixels>,
    viewport: Size<Pixels>,
) -> crate::overlay_pos::Placed {
    let button = crate::overlay_pos::Rect::new(
        bounds.origin.x.as_f32(),
        bounds.origin.y.as_f32(),
        bounds.size.width.as_f32(),
        bounds.size.height.as_f32(),
    );
    crate::overlay_pos::place(
        button,
        (panel_size.width.as_f32(), panel_size.height.as_f32()),
        crate::overlay_pos::Rect::new(
            0.,
            0.,
            viewport.width.as_f32(),
            viewport.height.as_f32(),
        ),
        crate::overlay_pos::Side::Bottom,
    )
}

/// 把已构建面板延迟绘制到触发钮的真实矩形下方（按钮与面板同属一个 `relative()` 包装层）。
pub(crate) fn anchored_menu(mut panel: AnyElement) -> Deferred {
    // 延迟到外层完成布局之后。canvas 铺满真实触发器，本帧直接取尺寸，无上帧缓存。
    deferred(
        canvas(
            move |bounds, window, cx| {
                let size = panel.layout_as_root(
                    size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                    window,
                    cx,
                );
                let pos = button_menu_position(bounds, size, window.viewport_size());
                panel.prepaint_at(point(px(pos.x), px(pos.y)), window, cx);
                panel
            },
            |_, mut panel, window, cx| panel.paint(window, cx),
        )
        .absolute()
        .inset_0(),
    )
}

/// Obsidian 导出菜单行：使用与导出弹窗 / 侧栏一致的黑曜石晶体线稿。
pub(crate) fn menu_item_obsidian<V: MenuHost>(
    key: &str,
    label: impl Into<String>,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    menu_item_base(
        key,
        obsidian_icon(m::ICON, mix(p.text_secondary, p.accent, hover)).into_any_element(),
        label,
        false,
        p,
        hover,
        cx,
    )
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
    let icon_fg = mix(p.text_secondary, p.accent, hover);
    menu_item_base(
        key,
        icon_el(icon, m::ICON, icon_fg).into_any_element(),
        label,
        false,
        p,
        hover,
        cx,
    )
    .when(checked, |d| d.child(icon_el(IconName::Check, 13., p.accent)))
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
        .bg(alpha_mul(p.accent_soft, hover))
        .items_center()
        .justify_between()
        .cursor_pointer()
        .text_size(px(m::FONT))
        .text_color(if checked {
            p.text
        } else {
            mix(p.text_secondary, p.accent, hover)
        })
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
        .focusable()
        .tab_index(0)
        .focus_visible(move |s| s.bg(alpha_mul(p.accent_soft, 0.9)))
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_menu_hover(&key_s, if *h { 1. } else { 0. });
            cx.notify();
        }))
}

fn menu_item_base<V: MenuHost>(
    key: &str,
    icon: AnyElement,
    label: impl Into<String>,
    danger: bool,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    menu_item_base_indented(key, icon, label, danger, p, hover, cx, 0)
}

fn menu_item_base_indented<V: MenuHost>(
    key: &str,
    icon: AnyElement,
    label: impl Into<String>,
    danger: bool,
    p: &Palette,
    hover: f32,
    cx: &mut Context<V>,
    depth: usize,
) -> Stateful<Div> {
    // V9 主稿：普通项悬停走选中蓝底 + 蓝字/蓝图标；危险项保持红字、中性悬停底。
    let fg = if danger {
        p.danger
    } else {
        mix(p.text, p.accent, hover)
    };
    let bg = if danger {
        alpha_mul(p.hover, hover)
    } else {
        alpha_mul(p.accent_soft, hover)
    };
    let key_s = key.to_string();
    let indent = depth as f32 * m::TREE_INDENT;
    let mut item = h_flex()
        .id(key_s.clone())
        .relative()
        .flex_shrink_0()
        .h(px(m::ROW_H))
        .pl(px(m::ROW_PAD_X + indent))
        .pr(px(m::ROW_PAD_X))
        .gap(px(m::ICON_GAP))
        .rounded(px(m::ROW_RADIUS))
        .bg(bg)
        .items_center()
        .cursor_pointer();
    for level in 0..depth {
        item = item.child(
            div()
                .absolute()
                .left(px(m::ROW_PAD_X + level as f32 * m::TREE_INDENT + m::TREE_GUIDE_OFFSET))
                .top(px(m::TREE_GUIDE_INSET_Y))
                .bottom(px(m::TREE_GUIDE_INSET_Y))
                .w(px(m::TREE_GUIDE_W))
                .bg(p.divider),
        );
    }
    let mut item = item.child(icon)
        .focusable()
        .tab_index(0)
        .focus_visible(move |s| {
            s.bg(if danger {
                alpha_mul(p.hover, 0.9)
            } else {
                alpha_mul(p.accent_soft, 0.9)
            })
        })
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
        );
    #[cfg(feature = "devtools")]
    { item = item.child(crate::devtools::named_rect_probe(&key_s)); }
    item.on_hover(cx.listener(move |this, h: &bool, _, cx| {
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

/// 分组分隔块：上下各 4px、左右各 5px 缩进 + 1px 细线，固定 9px 高（V9 `hr` 规范）。
pub(crate) fn menu_sep(p: &Palette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(m::SEP_PAD_X))
        .py(px(m::SEP_PAD_Y))
        .child(sep(p))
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
    /// 已推入行的自然内容宽度最大值（供自适应菜单按同源 fit 规则放宽）。
    content_width: f32,
    max_height: Option<f32>,
    surface: Option<Hsla>,
    blocks: Vec<MenuBlock>,
}

pub(crate) fn menu_panel(id: &'static str, width: f32) -> MenuPanel {
    MenuPanel {
        id,
        width,
        content_width: 0.0,
        max_height: None,
        surface: None,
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

    /// 覆盖菜单底色（剪藏「更多」菜单对齐 V9 浅灰浮壳；其余菜单仍用默认菜单底色）。
    pub(crate) fn with_surface(mut self, surface: Hsla) -> Self {
        self.surface = Some(surface);
        self
    }

    /// 开始一个新块；相邻非空块之间会渲染一条分隔线。
    pub(crate) fn block(&mut self) {
        self.blocks.push(MenuBlock {
            children: Vec::new(),
            heights: Vec::new(),
        });
    }

    /// 登记一行的自然内容宽度（`menu_item_content_width`），供 `fit_content_width` 放宽面板。
    pub(crate) fn note_content_width(&mut self, content_width: f32) {
        if content_width.is_finite() && content_width > self.content_width {
            self.content_width = content_width;
        }
    }

    /// 按已登记内容宽度放宽面板到 `fitted_menu_width`，不低于初始宽度（最小 204 / CopyAi fit），
    /// 并按视口安全宽夹紧。
    pub(crate) fn fit_content_width(&mut self, viewport_w: f32) {
        if self.content_width > 0.0 {
            let available =
                (viewport_w - crate::overlay_pos::SAFE_MARGIN * 2.0).max(1.0);
            let max_w = m::MAX_WIDTH.min(available);
            self.width = fitted_menu_width(self.content_width, viewport_w)
                .max(self.width)
                .min(max_w);
        }
    }

    pub(crate) fn width(&self) -> f32 {
        self.width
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
        menu_est_height(self.blocks.iter().map(|b| b.heights.as_slice()))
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
            .bg(self.surface.unwrap_or_else(|| menu_surface(p)))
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

/// 实色高不透明度弹层外壳（日期选择器等复合面板共用）。
///
/// 与 `menu_panel` 共用圆角、1px 描边与浮层阴影；表面取不透明 `p.raised`，
/// 避免底图透出显脏。调用方提供已按可用宽高限幅的滚动正文（`body` 的各段为
/// 其直接子元素，键盘滚动定位索引与子元素一一对应）。
pub(crate) fn popover_panel(
    p: &Palette,
    id: &'static str,
    width: f32,
    pad: f32,
    max_height: f32,
    body: Stateful<Div>,
) -> AnyElement {
    v_flex()
        .id(id)
        .w(px(width))
        .max_h(px(max_height))
        .p(px(pad))
        .rounded(px(crate::palette::RADIUS_POPOVER))
        .bg(p.raised)
        .border_1()
        .border_color(p.border)
        .shadow(popup_shadow(p.is_dark))
        .occlude()
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(body)
        .into_any_element()
}

/// 弹层按钮键盘焦点环：1px accent 描边，不覆盖主按钮墨底或选中态柔底。
pub(crate) fn popover_focus_outline(element: Stateful<Div>, p: &Palette) -> Stateful<Div> {
    let ring = p.accent;
    element
        .border_1()
        .border_color(crate::palette::transparent())
        .focus_visible(move |s| s.border_color(ring))
}

/// 弹层内的日期输入壳：与共享 `Input` 拆分，内部关闭默认外观。
pub(crate) fn popover_field_shell(p: &Palette) -> Div {
    div()
        .h(px(32.))
        .w_full()
        .min_w(px(0.))
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .bg(p.canvas)
        .border_1()
        .border_color(p.border)
        .flex()
        .items_center()
        .px(px(6.))
        .overflow_hidden()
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

/// 单行带图标菜单项的自然内容宽度（行内边距 + 图标 + 间距 + 文案 + 可选快捷键）。
pub(crate) fn menu_item_content_width(label: &str, shortcut: Option<&str>) -> f32 {
    let shortcut_w = shortcut.map_or(0.0, |sc| {
        m::ICON_GAP * 2.0 + est_text_width(sc, m::SHORTCUT_FONT)
    });
    m::ROW_PAD_X * 2.0
        + m::ICON
        + m::ICON_GAP
        + est_text_width(label, m::FONT)
        + shortcut_w
}

/// 菜单面板按内容自适应后的宽度：不低于 `WIDTH`，不超过 `MAX_WIDTH` 与视口安全宽。
pub(crate) fn fitted_menu_width(content_width: f32, viewport_w: f32) -> f32 {
    let available =
        (viewport_w - crate::overlay_pos::SAFE_MARGIN * 2.0).max(1.0);
    let max_w = m::MAX_WIDTH.min(available);
    let min_w = m::WIDTH.min(max_w);
    (content_width + m::PANEL_PAD * 2.0 + m::FIT_PAD).clamp(min_w, max_w)
}

/// 右键菜单实际 builder 是否渲染「复制给 Agent」行：
/// Item（回收站分支除外）、DetailMore、Folder（色板浮层除外）、Tag、QuietImage、
/// AppleImage、QuietBatch。ItemMore / FolderMore 的计划只含低频动作，不含 CopyAi。
pub(crate) fn context_menu_has_copy_ai(kind: &crate::ContextMenuKind) -> bool {
    use crate::ContextMenuKind::*;
    matches!(
        kind,
        Item(_)
            | DetailMore
            | Folder { .. }
            | Tag(_)
            | QuietImage { .. }
            | AppleImage { .. }
            | QuietBatch { .. }
    )
}

/// 「复制给 Agent」行所需菜单宽度：按当前平台真实快捷键与文案 fit，
/// 不低于 V9 最小宽度 `WIDTH`，并按视口安全宽夹紧（Mac 短快捷键仍保持 204）。
pub(crate) fn copy_ai_menu_width(shortcut: &str, viewport_w: f32) -> f32 {
    let content = menu_item_content_width(
        crate::i18n::t("复制给 Agent"),
        Some(shortcut),
    );
    fitted_menu_width(content, viewport_w)
}

/// 面板预估总高：与 `MenuPanel::est_height` 共用同一规则，纯布局计划与渲染同源。
pub(crate) fn menu_est_height<'a>(
    blocks: impl IntoIterator<Item = &'a [f32]>,
) -> f32 {
    let mut children_h = 0.0f32;
    let mut children_n = 0usize;
    let mut first = true;
    for heights in blocks {
        if heights.is_empty() {
            continue;
        }
        if !first {
            children_h += m::SEP_H;
            children_n += 1;
        }
        children_h += heights.iter().sum::<f32>();
        children_n += heights.len();
        first = false;
    }
    if children_n == 0 {
        return m::PANEL_PAD * 2.0;
    }
    m::PANEL_PAD * 2.0 + children_h + m::ITEM_GAP * (children_n as f32 - 1.0)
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

mod plan;
pub(crate) use plan::*;

#[cfg(test)]
#[path = "../../tests/unit/ui_menu_tests.rs"]
mod tests;
