//! 内容区：全出血纯白画廊、真瀑布流（按 BAND 唯一分桶）、等高行、列表、
//! 拖拽归类源、右键菜单、无遮罩悬浮搜索、已选筛选条、回收站常驻操作栏与缩略图密度浮岛。

use crate::api::{ItemId, ItemKind, ItemSummary};
use crate::bg::Job;
use crate::fake::{fmt_date_cn, fmt_size};
use crate::motion::overlay_frame;
use crate::palette::{alpha_mul, hex_to_hsla, inner_border_radius, mix, transparent};
use crate::site_name;
use crate::ui::card_exit::ExitVisual;
use crate::ui::empty_state::{classify_empty_state, EmptyContext, EmptyStateSpec};
use crate::ui::menu::{
    est_text_width, list_natural_height, menu_choice_item, menu_item, menu_panel, menu_section,
    wrapped_height,
};
use crate::ui::metrics::{self, menu as menu_metrics};
use crate::ui::skeleton;
use crate::ui::widgets::*;
use crate::{
    AppSpace, AppView, DragItems, DragThumbGhost, MarqueeDrag, MarqueeState, NavSel, PopupKind,
    PreviewSource, Sort, ViewMode, CLIP_CARD_GAP, CLIP_PAD_X, GRID_GAP, GRID_PAD_X,
    MASONRY_BAND, TOP_SAFE_H,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_virtual_list;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

/// 列表视图列宽与间距（行与列头共用的单一真相源）。
pub(crate) const LIST_DATE_W: f32 = 116.0;
pub(crate) const LIST_DIMS_W: f32 = 104.0;
pub(crate) const LIST_SIZE_W: f32 = 76.0;
pub(crate) const LIST_THUMB_W: f32 = 34.0;
pub(crate) const LIST_PAD_X: f32 = 10.0;
pub(crate) const LIST_COL_GAP: f32 = 12.0;
/// 列表列头高度（轻量一行，不参与虚拟列表行高）。
pub(crate) const LIST_HEADER_H: f32 = 28.0;

/// 列表列头定义（顺序与数据行列严格一致）：`(label, width)`，`None` 为占满剩余宽度的名称列。
pub(crate) fn list_columns() -> [(&'static str, Option<f32>); 4] {
    [
        (crate::i18n::t("名称"), None),
        (crate::i18n::t("尺寸"), Some(LIST_DIMS_W)),
        (crate::i18n::t("大小"), Some(LIST_SIZE_W)),
        (crate::i18n::t("日期"), Some(LIST_DATE_W)),
    ]
}

/// 列表列头显示条件：仅图库列表视图且有数据时渲染（空列表不渲染列头）。
pub(crate) fn list_header_visible(item_count: usize, mode: ViewMode, space: AppSpace) -> bool {
    item_count > 0 && mode == ViewMode::List && space == AppSpace::Gallery
}

/// 列表虚拟列表首行（顶部安全区 + 列头）占用的高度：列头必须排在悬浮顶栏之下，
/// 不能复用仅有 `TOP_SAFE_H` 的空白占位行（否则会被顶栏遮住）。
pub(crate) fn list_header_row_height(top_h: f32, header_visible: bool) -> f32 {
    if header_visible {
        top_h + LIST_HEADER_H
    } else {
        top_h
    }
}

/// 主色快捷色带：9 段柔和彩色 + 白 / 灰 / 黑 3 段中性色。
///
/// 色值刻意避开荧光感（比 Tailwind 500 更柔），连续拼接后仍耐看；
/// 顺序固定为红橙黄绿青蓝紫粉棕，色带与条件芯片共用同一份真相源。
const POPUP_COLORS: [(&str, &str); 12] = [
    ("#E5484D", "红"),
    ("#F76B15", "橙"),
    ("#E5B516", "黄"),
    ("#26A66C", "绿"),
    ("#12A8C4", "青"),
    ("#2563EB", "蓝"),
    ("#8B5CF6", "紫"),
    ("#E94898", "粉"),
    ("#8D491F", "棕"),
    ("#F5F5F5", "白"),
    ("#737378", "灰"),
    ("#1C1C1E", "黑"),
];

/// 彩色段数量（前 9 段），其余 3 段是中性色带。
const POPUP_CHROMA_COLORS: usize = 9;

const POPUP_EXTS: [&str; 8] = ["jpg", "png", "webp", "gif", "bmp", "tiff", "ico", "svg"];

/// 颜色条件芯片的名称：已知调色板给出「红色 / 蓝色」等；
/// 自定义色直接显示大写色号（与浮层调色板、条件芯片保持同一语义）。
pub(crate) fn color_filter_label(hex: &str) -> String {
    let needle = hex.trim();
    POPUP_COLORS
        .iter()
        .find(|(value, _)| value.eq_ignore_ascii_case(needle))
        .map(|(_, name)| crate::i18n::tf("{name}色", &[("name", crate::i18n::t(name).to_string())]))
        .unwrap_or_else(|| {
            crate::color_space::parse_hex(needle)
                .map(crate::color_space::rgb_to_hex)
                .unwrap_or_else(|| crate::i18n::t("自定义颜色").to_string())
        })
}

/// 阅读区「更多」菜单条目。
///
/// 信息面板开关只保留在阅读顶栏（`rp:inspector`）与 Ctrl/Cmd+I：
/// 这个菜单里绝不能再放第二个可勾选开关，否则同一个面板会出现两个同时
/// 高亮的入口（已在真机上确认过一次重复）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReaderMoreEntry {
    OpenOrigin,
    Snapshot,
    CopyMarkdown,
    CopyHtml,
}

/// 「复制全部标注」只在文章且确有标注时出现；快照/非文章/0 标注不占菜单位。
pub(crate) fn reader_more_copy_highlights_visible(is_article: bool, has_highlights: bool) -> bool {
    is_article && has_highlights
}

fn reader_more_entries(has_origin: bool, has_snapshot: bool) -> Vec<ReaderMoreEntry> {
    let mut entries = Vec::with_capacity(4);
    if has_origin {
        entries.push(ReaderMoreEntry::OpenOrigin);
    }
    if has_snapshot {
        entries.push(ReaderMoreEntry::Snapshot);
    }
    entries.push(ReaderMoreEntry::CopyMarkdown);
    entries.push(ReaderMoreEntry::CopyHtml);
    entries
}

/// 阅读器「···」菜单里 Quiet 分区的展示方案。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuietMorePlan {
    /// 主行标题与副标题。
    pub title: &'static str,
    pub subtitle: &'static str,
    /// 是否追加「Quiet 版本历史」入口（只有双向同步开启且已关联时才出现）。
    pub show_versions: bool,
}

/// 双向同步关闭时，Quiet 只保留单向导出：主行永远是「导出到 Quiet」，
/// 绝不出现「已在 Quiet 中 / 解除关联 / 版本历史」等双向同步入口。
pub(crate) fn quiet_more_plan(
    two_way_sync: bool,
    linked: bool,
    cli_missing: bool,
) -> QuietMorePlan {
    if !two_way_sync {
        return QuietMorePlan {
            title: crate::i18n::t("导出到 Quiet"),
            subtitle: if cli_missing {
                crate::i18n::t("未找到 Quiet 连接组件 · 点击查看指引")
            } else {
                crate::i18n::t("富文本文档 · 本地知识库")
            },
            show_versions: false,
        };
    }
    if linked {
        QuietMorePlan {
            title: crate::i18n::t("已在 Quiet 中"),
            subtitle: crate::i18n::t("打开 Quiet 文档 · 解除关联"),
            show_versions: true,
        }
    } else if cli_missing {
        QuietMorePlan {
            title: crate::i18n::t("导出到 Quiet"),
            subtitle: crate::i18n::t("未找到 Quiet 连接组件 · 点击查看指引"),
            show_versions: false,
        }
    } else {
        QuietMorePlan {
            title: crate::i18n::t("导出到 Quiet"),
            subtitle: crate::i18n::t("富文本文档 · 本地知识库"),
            show_versions: false,
        }
    }
}

/// 卡片站点行图标：有采集到的站点图标时用图片，否则回退地球字形。
#[derive(Debug, Clone, PartialEq, Eq)]
enum SiteRowIcon {
    Favicon(std::path::PathBuf),
    Globe,
}

fn site_row_icon(site_icon: Option<&std::path::Path>) -> SiteRowIcon {
    match site_icon {
        Some(path) => SiteRowIcon::Favicon(path.to_path_buf()),
        None => SiteRowIcon::Globe,
    }
}

/// 站点行图标元素：12px、3px 内圆角、Cover 裁切，尺寸与站点文字行对齐。
fn site_row_icon_el(icon: SiteRowIcon, p: &crate::palette::Palette) -> AnyElement {
    match icon {
        SiteRowIcon::Favicon(path) => crate::ui::widgets::asset_img(path)
            .w(px(12.))
            .h(px(12.))
            .flex_shrink_0()
            .rounded(px(3.))
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        SiteRowIcon::Globe => icon_el(IconName::Globe, 10.5, p.text_tertiary).into_any_element(),
    }
}

mod banners;
mod compact_filter;
mod filter_color;
mod filter_picker;
pub(crate) mod filter_popup;
mod quiet_filter;
mod popup;
mod reader_more;
mod clip_images;
mod clip_images_controls;
mod clip_images_tiles;
mod rating_filter;
mod rows;
mod tiles;
pub(crate) use tiles::is_animated_tile_ext;
mod workspace;

/// 中栏内容区的叠加层。GPUI 按子元素顺序绘制，靠后者盖住靠前者。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContentLayer {
    /// 滚动网格 / 空态 / 骨架。
    Body,
    /// 顶部动态横幅：回收站常驻操作栏与已选筛选条件条。
    TopBanner,
    /// 搜索输入条：剪藏停靠在顶栏下缘，图库悬浮在顶栏带中央。
    SearchBar,
    /// 顶栏轻胶囊，连同按钮内部向下伸出顶栏带的悬停提示气泡。
    Toolbar,
    /// 顶部导入进度细线。
    ImportProgress,
    /// 底部视图浮岛。
    ViewDock,
}

/// 内容区叠加层的唯一绘制顺序（数组靠后者绘在更上层），`render_content` 按此拼装。
///
/// 顶栏按钮的悬停气泡长在按钮内部：顶栏 52px 高，气泡从 44px 起向下伸出，
/// 正好落进 52px 起的回收站横幅 / 已选条件条区域。顶栏必须晚于横幅绘制，
/// 气泡才不会被压住下半截。剪藏搜索条同样停在顶栏下缘（52px 起）、与气泡同位，
/// 所以排在顶栏之前；图库的悬浮搜索胶囊盖在顶栏带中央，必须排在顶栏之后。
pub(crate) fn content_layer_order(is_clips: bool, search_open: bool) -> Vec<ContentLayer> {
    let mut order = vec![ContentLayer::Body, ContentLayer::TopBanner];
    if search_open && is_clips {
        order.push(ContentLayer::SearchBar);
    }
    order.push(ContentLayer::Toolbar);
    if search_open && !is_clips {
        order.push(ContentLayer::SearchBar);
    }
    order.push(ContentLayer::ImportProgress);
    order.push(ContentLayer::ViewDock);
    order
}

/// 剪藏卡片来源行日期：与最新稿一致固定显示月/日（如 `12/13`），不随时间流逝改写。
fn fmt_clip_card_date(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(dt) = Local.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    dt.format("%m/%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn toolbar_layer_keeps_hover_tips_above_top_banner() {
        for is_clips in [false, true] {
            for search_open in [false, true] {
                let order = content_layer_order(is_clips, search_open);
                let rank = |layer: ContentLayer| {
                    order
                        .iter()
                        .position(|it| *it == layer)
                        .unwrap_or_else(|| panic!("缺少 {layer:?} 层（{order:?}）"))
                };
                // 正文在最底；顶栏气泡必须完整浮在条件条 / 回收站横幅之上。
                assert!(rank(ContentLayer::Body) < rank(ContentLayer::TopBanner));
                assert!(
                    rank(ContentLayer::TopBanner) < rank(ContentLayer::Toolbar),
                    "顶栏晚于顶部横幅绘制，悬停气泡才不会被压住（{order:?}）"
                );
                assert_eq!(
                    order.iter().filter(|it| **it == ContentLayer::Toolbar).count(),
                    1,
                    "顶栏只能有一层"
                );
                assert_eq!(
                    order
                        .iter()
                        .filter(|it| **it == ContentLayer::SearchBar)
                        .count(),
                    usize::from(search_open),
                    "搜索条只在展开时占一层"
                );
                if search_open {
                    let search = rank(ContentLayer::SearchBar);
                    if is_clips {
                        assert!(
                            search < rank(ContentLayer::Toolbar),
                            "停靠在顶栏下缘的剪藏搜索条不能压住向下伸出的气泡（{order:?}）"
                        );
                    } else {
                        assert!(
                            search > rank(ContentLayer::Toolbar),
                            "图库悬浮搜索胶囊要盖在顶栏带之上（{order:?}）"
                        );
                    }
                }
            }
        }
    }

    #[::core::prelude::v1::test]
    fn popup_color_ribbon_keeps_nine_chroma_and_three_neutrals() {
        assert_eq!(POPUP_COLORS.len(), 12);
        assert_eq!(POPUP_CHROMA_COLORS, 9, "彩色段 9 段（红橙黄绿青蓝紫粉棕）");
        assert_eq!(
            POPUP_COLORS.len() - POPUP_CHROMA_COLORS,
            3,
            "右侧中性色带固定白 / 灰 / 黑 3 段"
        );
        assert_eq!(POPUP_COLORS[9].1, "白");
        assert_eq!(POPUP_COLORS[10].1, "灰");
        assert_eq!(POPUP_COLORS[11].1, "黑");
    }

    #[::core::prelude::v1::test]
    fn color_chip_labels_use_chinese_names_and_hex_fallback() {
        assert_eq!(color_filter_label("#E5484D"), "红色");
        assert_eq!(color_filter_label("#2563eb"), "蓝色", "大小写不敏感");
        assert_eq!(color_filter_label("#123456"), "#123456");
        assert_eq!(color_filter_label("123456"), "#123456");
        assert_eq!(color_filter_label("#12"), "自定义颜色");
        assert_eq!(color_filter_label(""), "自定义颜色");
    }

    #[::core::prelude::v1::test]
    fn reader_more_menu_keeps_one_inspector_entry_point() {
        // 信息面板只能有阅读顶栏一个开关；「更多」菜单不得再出现第二个可勾选项。
        // 原文 / 离线快照 / 复制都只在这里出现一次，顺序固定。
        assert_eq!(
            reader_more_entries(false, false),
            vec![ReaderMoreEntry::CopyMarkdown, ReaderMoreEntry::CopyHtml]
        );
        assert_eq!(
            reader_more_entries(true, false),
            vec![
                ReaderMoreEntry::OpenOrigin,
                ReaderMoreEntry::CopyMarkdown,
                ReaderMoreEntry::CopyHtml
            ]
        );
        assert_eq!(
            reader_more_entries(false, true),
            vec![
                ReaderMoreEntry::Snapshot,
                ReaderMoreEntry::CopyMarkdown,
                ReaderMoreEntry::CopyHtml
            ]
        );
        assert_eq!(
            reader_more_entries(true, true),
            vec![
                ReaderMoreEntry::OpenOrigin,
                ReaderMoreEntry::Snapshot,
                ReaderMoreEntry::CopyMarkdown,
                ReaderMoreEntry::CopyHtml
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn reader_more_menu_quiet_section_keeps_only_one_way_export() {
        // 双向同步关闭：无论是否已关联，都只保留单向「导出到 Quiet」，绝不出现版本历史。
        assert_eq!(
            quiet_more_plan(false, false, false),
            QuietMorePlan {
                title: "导出到 Quiet",
                subtitle: "富文本文档 · 本地知识库",
                show_versions: false,
            }
        );
        assert_eq!(
            quiet_more_plan(false, true, false),
            quiet_more_plan(false, false, false)
        );
        let missing = quiet_more_plan(false, true, true);
        assert_eq!(missing.title, "导出到 Quiet");
        assert!(!missing.show_versions);
        // 开关打开后「已关联」与版本历史才恢复（底层能力未被删除）。
        let linked = quiet_more_plan(true, true, false);
        assert_eq!(linked.title, "已在 Quiet 中");
        assert!(linked.show_versions);
    }

    #[::core::prelude::v1::test]
    fn site_row_icon_prefers_favicon_and_falls_back_to_globe() {
        // 两态契约：没有站点图标时地球字形，有文件时切换为图片。
        assert_eq!(site_row_icon(None), SiteRowIcon::Globe);
        let path = std::path::PathBuf::from("library/files/site-icon.png");
        assert_eq!(
            site_row_icon(Some(path.as_path())),
            SiteRowIcon::Favicon(path)
        );
    }

    #[::core::prelude::v1::test]
    fn marquee_rows_hits_only_intersecting_tiles() {
        // 3 列 × 200px 方格（1:1，边长 200）+ 12 gap、顶部安全区 56。
        let layout = MarqueeLayout {
            mode: ViewMode::Rows,
            cols: 3,
            tile_w: 200.0,
            avail_w: 624.0,
            tile_scale: 240.0,
            top_h: TOP_SAFE_H,
        };
        let row_h = 200.0 + GRID_GAP;
        // 只框第 0 行的第 0、1 两张卡。
        let hits = marquee_index_hits(&layout, 9, 0.0, TOP_SAFE_H, 410.0, TOP_SAFE_H + 60.0);
        assert_eq!(hits, vec![0, 1]);
        // 框住第 1 行整行 → 3、4、5。
        let y = TOP_SAFE_H + row_h;
        let hits = marquee_index_hits(&layout, 9, 0.0, y, 624.0, y + 100.0);
        assert_eq!(hits, vec![3, 4, 5]);
        // 空库 / 零面积选框不命中。
        assert!(marquee_index_hits(&layout, 0, 0.0, 0.0, 500.0, 500.0).is_empty());
        assert!(marquee_index_hits(&layout, 9, 100.0, TOP_SAFE_H, 100.0, TOP_SAFE_H).is_empty());
        // 调用方把视口 y 加上滚动偏移后传入内容坐标；
        // 视口里框住滚动后第 1 行的 10px 窄条，换算后应只命中该行首卡。
        let hits = marquee_index_hits(&layout, 9, 0.0, y, 100.0, y + 10.0);
        assert_eq!(hits, vec![3]);
    }

    #[::core::prelude::v1::test]
    fn marquee_list_mode_works_single_column() {
        let layout = MarqueeLayout {
            mode: ViewMode::List,
            cols: 1,
            tile_w: 624.0,
            avail_w: 624.0,
            tile_scale: 240.0,
            top_h: TOP_SAFE_H,
        };
        // 列表每行 48px：框第 0..2 行。
        let hits = marquee_index_hits(
            &layout,
            5,
            0.0,
            TOP_SAFE_H + 10.0,
            624.0,
            TOP_SAFE_H + 100.0,
        );
        assert_eq!(hits, vec![0, 1, 2]);
        // 越过尾部不越界。
        let hits = marquee_index_hits(&layout, 2, 0.0, TOP_SAFE_H, 624.0, 9999.0);
        assert_eq!(hits, vec![0, 1]);
    }
}

/// 框选拖拽的影子视图：选框本身画在网格容器上，不需要跟手缩略图。
struct EmptyDragGhost;

impl Render for EmptyDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// 框选几何参数：与 `rebuild_rows` 里的布局常量一一对应。
#[derive(Clone, Copy)]
pub(crate) struct MarqueeLayout {
    pub mode: ViewMode,
    pub cols: usize,
    pub tile_w: f32,
    pub avail_w: f32,
    pub tile_scale: f32,
    pub top_h: f32,
}

fn rect_intersects(x: f32, y: f32, w: f32, h: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
    x < x1 && x + w > x0 && y < y1 && y + h > y0
}

/// 行/列表模式的框选命中（内容坐标）；瀑布流由调用方按卡片矩形单独处理。
fn marquee_index_hits(
    layout: &MarqueeLayout,
    items_len: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
) -> Vec<usize> {
    if items_len == 0 || x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    match layout.mode {
        ViewMode::Rows => {
            let cols = layout.cols.max(1);
            let gap = GRID_GAP;
            let row_tile_h = layout.tile_w;
            let row_h = row_tile_h + gap;
            let first_row = (((y0 - layout.top_h) / row_h).floor().max(0.0)) as usize;
            let last_row = (((y1 - layout.top_h) / row_h).ceil().max(0.0)) as usize;
            for r in first_row..=last_row {
                let ry = layout.top_h + r as f32 * row_h;
                if !rect_intersects(0.0, ry, layout.avail_w, row_tile_h, x0, y0, x1, y1) {
                    continue;
                }
                for c in 0..cols {
                    let ix = r * cols + c;
                    if ix >= items_len {
                        break;
                    }
                    let cx0 = c as f32 * (layout.tile_w + gap);
                    if rect_intersects(cx0, ry, layout.tile_w, row_tile_h, x0, y0, x1, y1) {
                        out.push(ix);
                    }
                }
            }
        }
        ViewMode::List => {
            let first = (((y0 - layout.top_h) / 48.0).floor().max(0.0)) as usize;
            let last = (((y1 - layout.top_h) / 48.0).ceil().max(0.0)) as usize;
            for r in first..=last {
                if r >= items_len {
                    break;
                }
                let ry = layout.top_h + r as f32 * 48.0;
                if rect_intersects(0.0, ry, layout.avail_w, 48.0, x0, y0, x1, y1) {
                    out.push(r);
                }
            }
        }
        ViewMode::Waterfall => {}
    }
    out
}

impl AppView {
    /// 框选拖拽：把窗口坐标换算成内容坐标，实时选中与选框相交的卡片。
    pub(crate) fn on_grid_drag_move(
        &mut self,
        ev: &DragMoveEvent<MarqueeDrag>,
        cx: &mut Context<Self>,
    ) {
        if self.space != AppSpace::Gallery || self.collection.items.is_empty() {
            return;
        }
        let Some((anchor, base)) = self.collection.marquee_anchor.clone() else {
            return;
        };
        let bounds = ev.bounds;
        let pos = ev.event.position;
        let width = bounds.size.width.as_f32().max(1.0);
        let height = bounds.size.height.as_f32().max(1.0);
        // 视口本地坐标（夹在网格区域内），再叠加滚动偏移得到内容坐标。
        let local = |p: Point<Pixels>| {
            (
                (p.x - bounds.origin.x).as_f32().clamp(0.0, width),
                (p.y - bounds.origin.y).as_f32().clamp(0.0, height),
            )
        };
        let (sx, sy) = local(anchor);
        let (px_, py) = local(pos);
        let scroll_top = (-self.collection.list_handle.offset().y.as_f32()).max(0.0);
        let x0 = sx.min(px_);
        let x1 = sx.max(px_);
        let y0 = sy.min(py) + scroll_top;
        let y1 = sy.max(py) + scroll_top;

        let hits = self.marquee_hit_ids(x0, y0, x1, y1);
        let base_set: std::collections::HashSet<&str> = base.iter().map(String::as_str).collect();
        let hit_set: std::collections::HashSet<&str> = hits.iter().map(String::as_str).collect();
        // 按条目顺序生成选区，工具条与检查器等既有逻辑拿到的顺序保持稳定。
        let next: Vec<ItemId> = self
            .collection
            .items
            .iter()
            .filter(|item| {
                base_set.contains(item.id.as_str()) || hit_set.contains(item.id.as_str())
            })
            .map(|item| item.id.clone())
            .collect();
        let changed = next != self.collection.selection;
        self.collection.selection = next;
        self.collection.marquee = Some(MarqueeState {
            start: anchor,
            current: pos,
            bounds,
            active: true,
        });
        if changed {
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            cx.notify();
        }
    }

    /// 结束框选：把实时选区同步给检查器/工具条等下游，只发一次后台 Job。
    pub(crate) fn finish_marquee(&mut self, cx: &mut Context<Self>) {
        let was_active = self
            .collection
            .marquee
            .as_ref()
            .map(|m| m.active)
            .unwrap_or(false);
        self.collection.marquee = None;
        self.collection.marquee_anchor = None;
        if was_active {
            self.load_selection();
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            cx.notify();
        }
    }

    /// 框选命中测试：矩形使用内容坐标（y 已含滚动偏移）。
    fn marquee_hit_ids(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<ItemId> {
        if self.collection.items.is_empty() || x1 <= x0 || y1 <= y0 {
            return Vec::new();
        }
        let top_h = TOP_SAFE_H + self.top_banner_extra();
        let list_header = list_header_visible(
            self.collection.items.len(),
            self.navigation.view_mode,
            self.space,
        );
        let top_h = if self.navigation.view_mode == ViewMode::List {
            list_header_row_height(top_h, list_header)
        } else {
            top_h
        };
        let layout = MarqueeLayout {
            mode: self.navigation.view_mode,
            cols: self.collection.cols,
            tile_w: self.collection.tile_w,
            avail_w: self.collection.avail_w,
            tile_scale: self.navigation.tile_scale,
            top_h,
        };
        let indices = match self.navigation.view_mode {
            ViewMode::Waterfall => self
                .collection
                .mason
                .iter()
                .filter(|card| {
                    rect_intersects(
                        card.x,
                        card.y,
                        self.collection.tile_w,
                        card.h,
                        x0,
                        y0,
                        x1,
                        y1,
                    )
                })
                .map(|card| card.ix)
                .collect(),
            _ => marquee_index_hits(&layout, self.collection.items.len(), x0, y0, x1, y1),
        };
        indices
            .into_iter()
            .filter_map(|ix| {
                self.collection
                    .items
                    .get(ix)
                    .filter(|item| item.origin.is_none())
                    .map(|item| item.id.clone())
            })
            .collect()
    }
}
