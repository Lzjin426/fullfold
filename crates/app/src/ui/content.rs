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
    Sort, ViewMode, CLIP_CARD_GAP, CLIP_PAD_X, GRID_GAP, GRID_PAD_X, MASONRY_BAND,
    TOP_SAFE_H,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_virtual_list;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Instant;

const POPUP_COLORS: [(&str, &str); 12] = [
    ("#EF4444", "红"),
    ("#F97316", "橙"),
    ("#EAB308", "黄"),
    ("#10B981", "绿"),
    ("#06B6D4", "青"),
    ("#3B82F6", "蓝"),
    ("#8B5CF6", "紫"),
    ("#EC4899", "粉"),
    ("#92400E", "棕"),
    ("#F5F5F5", "白"),
    ("#737373", "灰"),
    ("#171717", "黑"),
];

const POPUP_EXTS: [&str; 8] = ["jpg", "png", "webp", "gif", "bmp", "tiff", "ico", "svg"];

/// 主色网格固定列数：12 色排成整齐对称的 6 × 2 两行。
const POPUP_COLOR_COLS: usize = 6;

/// 筛选弹层统一胶囊芯片外壳：未选中浅灰微边，选中墨黑实底（深色模式自动反转为近白）。
///
/// 标签与格式两套筛选都从这一个入口出皮肤，避免再出现「实心灰胶囊」与
/// 「白底细边框方框」两种方言。
fn filter_chip_shell(
    key: &str,
    selected: bool,
    hover: f32,
    p: &crate::palette::Palette,
) -> Stateful<Div> {
    let bg = if selected {
        p.text
    } else {
        mix(p.subtle, p.hover, hover)
    };
    div()
        .id(key.to_string())
        .h(px(24.))
        .px(px(metrics::SPACE_8))
        .rounded(px(crate::palette::RADIUS_PILL))
        .bg(bg)
        .border_1()
        .border_color(if selected {
            p.text
        } else {
            alpha_mul(p.border, 0.8)
        })
        .flex()
        .items_center()
        .cursor_pointer()
        .text_size(px(11.5))
        .text_color(if selected { p.canvas } else { p.text_secondary })
}

/// 主色网格每格宽度：可用宽度六等分，色块在格内居中，两行严格对齐。
fn color_cell_width(avail_w: f32) -> f32 {
    (avail_w / POPUP_COLOR_COLS as f32).max(24.0)
}

/// 阅读区「更多」菜单条目。
///
/// 信息面板开关只保留在阅读顶栏（`rp:inspector`）与 Ctrl/Cmd+I：
/// 这个菜单里绝不能再放第二个可勾选开关，否则同一个面板会出现两个同时
/// 高亮的入口（已在真机上确认过一次重复）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReaderMoreEntry {
    Snapshot,
    CopyMarkdown,
    CopyHtml,
}

fn reader_more_entries(has_snapshot: bool) -> Vec<ReaderMoreEntry> {
    let mut entries = Vec::with_capacity(3);
    if has_snapshot {
        entries.push(ReaderMoreEntry::Snapshot);
    }
    entries.push(ReaderMoreEntry::CopyMarkdown);
    entries.push(ReaderMoreEntry::CopyHtml);
    entries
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
        SiteRowIcon::Favicon(path) => img(path)
            .w(px(12.))
            .h(px(12.))
            .flex_shrink_0()
            .rounded(px(3.))
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        SiteRowIcon::Globe => icon_el(IconName::Globe, 10.5, p.text_tertiary).into_any_element(),
    }
}

impl AppView {
    pub fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        // Quiet 图库是图像空间里的只读特殊视图，不来自图库条目列表。
        if self.quiet_gallery_active() {
            return self.render_quiet_gallery(window, cx);
        }
        // 图库详情只替换中间工作区；左侧栏/右侧检查器由根层保持原样。
        if self.space == AppSpace::Gallery
            && self
                .overlay
                .as_ref()
                .map(|ov| ov.mode == crate::PreviewMode::Detail)
                .unwrap_or(false)
        {
            return self.render_detail_view(window, cx);
        }
        let toolbar = self.render_toolbar(window, cx);

        let this = cx.entity();
        let rows = self.rows.clone();
        let is_clips = self.space == AppSpace::Clips;
        let mode_tag = if is_clips {
            "clips"
        } else {
            match self.view_mode {
                ViewMode::Waterfall => "w",
                ViewMode::Rows => "r",
                ViewMode::List => "l",
            }
        };
        let grid_id = format!("grid-{mode_tag}-{}", self.cols);
        let list_handle = self.list_handle.clone();
        let grid = v_virtual_list(this, grid_id, rows, move |app, range, window, cx| {
            app.render_row_range(range, window, cx)
        })
        .track_scroll(&list_handle)
        .size_full();

        let fade = self.view_fade.value(Instant::now()).clamp(0.0, 1.0);
        let empty = self.items.is_empty();

        let mut area = if is_clips {
            let w = if self.clip_focus_mode {
                0.0
            } else {
                self.content_w
            };
            v_flex()
                .relative()
                .w(px(w))
                .flex_shrink_0()
                .min_h(px(0.))
                .h_full()
                .bg(p.sidebar)
                .when(w > 1.0, |d| d.border_r_1().border_color(p.divider))
                .overflow_hidden()
        } else {
            v_flex()
                .relative()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .h_full()
                .bg(p.canvas)
                .overflow_hidden()
        };
        if is_clips && self.clip_focus_mode {
            return area;
        }

        // 统一在容器层承接空白区按下：框选锚点 + 取消选中 + 失焦搜索条（保留结果）+ 关闭右键菜单。
        // 拖拽超过阈值后由 `on_grid_drag_move` 接管，实时框选经过的卡片。
        let grid_area = div()
            .id("gallery-grid-area")
            .relative()
            .flex_1()
            .min_h(px(0.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.context_menu = None;
                    if this.search_open {
                        this.dismiss_search_bar(window, cx);
                    }
                    this.grid_focus.focus(window, cx);
                    // 框选只用于图库网格；剪藏流保持原有的「点空白清选区」。
                    let additive =
                        ev.modifiers.control || ev.modifiers.platform || ev.modifiers.shift;
                    this.marquee = None;
                    this.marquee_anchor = (this.space == AppSpace::Gallery)
                        .then(|| (ev.position, if additive { this.selection.clone() } else { Vec::new() }));
                    if !additive && !this.selection.is_empty() {
                        this.selection.clear();
                        this.load_selection();
                        cx.notify();
                    }
                }),
            )
            .on_drag(MarqueeDrag, |_, _, _, cx| cx.new(|_| EmptyDragGhost))
            .on_drag_move::<MarqueeDrag>(cx.listener(
                |this, ev: &DragMoveEvent<MarqueeDrag>, _, cx| {
                    this.on_grid_drag_move(ev, cx);
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_marquee(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_marquee(cx)),
            )
            .on_mouse_move(
                cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    // 在窗口外松开等收不到 mouse_up 的情况下，靠下一次悬停移动收尾。
                    if this.marquee_anchor.is_some()
                        && ev.pressed_button != Some(MouseButton::Left)
                    {
                        this.finish_marquee(cx);
                    }
                }),
            )
            .child(grid)
            .child(Scrollbar::vertical(&self.list_handle).viewport_from_layout());
        let grid_area = {
            let mut area = grid_area;
            if let Some(m) = self.marquee.as_ref().filter(|m| m.active) {
                let x0 = m.start.x.min(m.current.x) - m.bounds.origin.x;
                let y0 = m.start.y.min(m.current.y) - m.bounds.origin.y;
                let w = (m.start.x.max(m.current.x) - m.start.x.min(m.current.x)).max(px(1.));
                let h = (m.start.y.max(m.current.y) - m.start.y.min(m.current.y)).max(px(1.));
                area = area.child(
                    div()
                        .absolute()
                        .left(x0)
                        .top(y0)
                        .w(w)
                        .h(h)
                        .rounded(px(4.))
                        .bg(alpha_mul(p.accent, 0.10))
                        .border_1()
                        .border_color(alpha_mul(p.accent, 0.85)),
                );
            }
            area
        };

        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };
        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .px(px(pad_x))
            .opacity(fade)
            .child(grid_area);

        let now = Instant::now();
        let show_skeleton =
            empty && self.loading.is_visible(now) && self.load_error.is_none() && self.lib.is_some();
        let awaiting = empty && self.loading.is_pending() && self.load_error.is_none();
        if show_skeleton {
            body = body.child(self.render_skeleton(now));
        } else if empty && !awaiting {
            body = body.child(self.render_empty_state(cx));
        }

        area = area.child(body).child(toolbar);

        // 顶部上下文横幅（回收站常驻操作栏 或 已选筛选条件条）
        if let Some(banner) = self.render_top_banner(cx) {
            area = area.child(banner);
        }

        // 顶部导入进度细线
        if let Some(im) = &self.import {
            let frac = im.progress.clamp(0.0, 1.0);
            let width = (self.content_w.max(60.0)) * frac;
            area = area.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.5))
                    .bg(p.subtle)
                    .child(div().h_full().bg(p.accent).w(px(width))),
            );
        }

        // 底部浮岛：仅图库模式展示视图+密度缩放（剪藏模式只放文章，底部干净无冲突切换）
        if !is_clips {
            const DOCK_W: f32 = 166.0;
            let dock_left = ((self.content_w - DOCK_W) * 0.5).max(16.0);
            let mut vp = h_flex()
                .absolute()
                .bottom(px(16.))
                .left(px(dock_left))
                .w(px(DOCK_W))
                .h(px(34.))
                .px(px(4.))
                .gap(px(2.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .items_center()
                .justify_center()
                .shadow(pill_shadow(p.is_dark));

            for (mode, icon, key) in [
                (ViewMode::Waterfall, IconName::LayoutGrid, "fg:view:waterfall"),
                (ViewMode::Rows, IconName::Rows3, "fg:view:rows"),
                (ViewMode::List, IconName::List, "fg:view:list"),
            ] {
                let active = self.view_mode == mode;
                let hover = self.hover_value(key);
                let bg = if active {
                    p.active
                } else if hover > 0.001 {
                    alpha_mul(p.hover, hover)
                } else {
                    transparent()
                };
                let fg = if active { p.text } else { p.text_secondary };
                vp = vp.child(
                    div()
                        .id(key)
                        .w(px(28.))
                        .h(px(26.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icon_el(icon, metrics::ICON_TOOLBAR, fg))
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if this.view_mode != mode {
                                this.view_mode = mode;
                                this.restart_view_fade();
                                this.reset_scroll_pending = true;
                                this.layout_sig = (255, 0, 0, 0, false);
                                this.save_preferences();
                                #[cfg(feature = "devtools")]
                                {
                                    this.dev_dirty = true;
                                }
                                this.grid_focus.focus(window, cx);
                            }
                            cx.notify();
                        })),
                );
            }

            // 细竖分隔线 + 缩略图密度缩放（- / +）
            let zoom_out_h = self.hover_value("fg:zoom:out");
            let zoom_in_h = self.hover_value("fg:zoom:in");
            let can_zoom_out = self.tile_scale > 145.0 && self.view_mode != ViewMode::List;
            let can_zoom_in = self.tile_scale < 355.0 && self.view_mode != ViewMode::List;
            vp = vp
                .child(div().w(px(1.)).h(px(16.)).mx(px(3.)).bg(p.divider))
                .child(
                    div()
                        .id("fg:zoom:out")
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(if can_zoom_out {
                            alpha_mul(p.hover, zoom_out_h)
                        } else {
                            transparent()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(can_zoom_out, |d| d.cursor_pointer())
                        .text_size(px(metrics::ICON_TOOLBAR))
                        .text_color(if can_zoom_out {
                            p.text_secondary
                        } else {
                            alpha_mul(p.text_tertiary, 0.4)
                        })
                        .child("−")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("fg:zoom:out", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if can_zoom_out {
                                this.adjust_tile_scale(-28.0);
                                cx.notify();
                            }
                        })),
                )
                .child(
                    div()
                        .id("fg:zoom:in")
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(if can_zoom_in {
                            alpha_mul(p.hover, zoom_in_h)
                        } else {
                            transparent()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(can_zoom_in, |d| d.cursor_pointer())
                        .text_size(px(metrics::ICON_TOOLBAR))
                        .text_color(if can_zoom_in {
                            p.text_secondary
                        } else {
                            alpha_mul(p.text_tertiary, 0.4)
                        })
                        .child("+")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("fg:zoom:in", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if can_zoom_in {
                                this.adjust_tile_scale(28.0);
                                cx.notify();
                            }
                        })),
                );

            area = area.child(vp);
        }

        // 搜索输入栏：
        // - 剪藏窄栏模式：整齐停靠在顶栏下方，单层无套娃，绝不挡顶栏按钮；
        // - 图库宽画廊模式：顶部居中悬浮轻胶囊，边看结果边直接点图。
        if self.search_open {
            let close_hover = self.hover_value("search:close");
            let has_text = !self.search_text.trim().is_empty();
            let search_inner = h_flex()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .items_center()
                .child(Input::new(&self.search).appearance(false));
            let close_btn = div()
                .id("search:close")
                .w(px(22.))
                .h(px(22.))
                .rounded(px(11.))
                .bg(alpha_mul(p.hover, close_hover))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_pointer()
                .child(icon_el(IconName::X, 13., p.text_secondary))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("search:close", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if has_text {
                        this.clear_search(window, cx);
                    } else {
                        this.dismiss_search_bar(window, cx);
                    }
                }));

            if is_clips {
                area = area.child(
                    h_flex()
                        .absolute()
                        .top(px(52.))
                        .left(px(CLIP_PAD_X))
                        .right(px(CLIP_PAD_X))
                        .h(px(34.))
                        .px(px(10.))
                        .gap(px(6.))
                        .rounded(px(9.))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.accent)
                        .items_center()
                        .shadow(pill_shadow(p.is_dark))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(icon_el(IconName::Search, 14., p.accent))
                        .child(search_inner)
                        .child(close_btn),
                );
            } else {
                let search_w = 420.0f32.min((self.content_w - 32.0).max(240.0));
                let search_left = ((self.content_w - search_w) * 0.5).max(16.0);
                area = area.child(
                    h_flex()
                        .absolute()
                        .top(px(10.))
                        .left(px(search_left))
                        .w(px(search_w))
                        .h(px(36.))
                        .px(px(12.))
                        .gap(px(8.))
                        .rounded(px(18.))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.accent)
                        .items_center()
                        .shadow(popup_shadow(p.is_dark))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(icon_el(IconName::Search, 15., p.accent))
                        .child(search_inner)
                        .child(close_btn),
                );
            }
        }

        area.image_cache(self.image_cache.clone())
    }

    fn render_empty_state(&self, cx: &mut Context<Self>) -> Div {
        let filter_count = self.conds.count();
        let ctx = EmptyContext {
            space: self.space,
            nav: &self.nav,
            total_in_space: self.counts.all + self.counts.archived + self.counts.trashed,
            search_text: &self.search_text,
            filter_count,
            load_error: self.load_error.as_deref(),
        };
        let scene = classify_empty_state(&ctx);
        let spec = EmptyStateSpec::page(scene, &ctx);
        let hover = (
            self.hover_value("empty:primary"),
            self.hover_value("empty:secondary"),
        );
        crate::ui::empty_state::render_empty_state(&self.palette, &spec, hover, cx)
    }

    /// 017：与真实卡片同形的骨架层。仅在“超过 300ms 且当前没有旧数据”时由调用方挂载。
    /// 相位以骨架首次展示的稳定时间点为原点，首行位置与 `rebuild_rows` 的顶部安全区一致。
    fn render_skeleton(&self, now: Instant) -> Div {
        let p = self.palette;
        let origin = self.loading.shown_at().unwrap_or(now);
        let phase = skeleton::shimmer_phase(origin, now);
        let is_clips = self.space == AppSpace::Clips;
        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };
        let top_h = if is_clips {
            self.clips_top_h()
        } else {
            TOP_SAFE_H + self.top_banner_extra()
        };
        let mut layer = v_flex()
            .absolute()
            .inset_0()
            .px(px(pad_x))
            .pt(px(top_h))
            .overflow_hidden()
            .gap(px(if is_clips { CLIP_CARD_GAP } else { GRID_GAP }))
            .occlude();
        if is_clips {
            let w = self.avail_w.max(120.0);
            let cover_h = Self::clip_cover_h(w);
            let card_h = cover_h + 64.0;
            for _ in 0..3 {
                layer = layer.child(skeleton::skeleton_feed_card(&p, w, cover_h, card_h, phase));
            }
        } else {
            match self.view_mode {
                ViewMode::List => {
                    for _ in 0..8 {
                        layer = layer
                            .child(skeleton::skeleton_list_row(&p, self.avail_w, 46.0, phase));
                    }
                }
                _ => {
                    let cols = self.cols.max(1);
                    let tile_w = self.tile_w;
                    let tile_h = (self.tile_scale * 0.84).clamp(130.0, 260.0);
                    for _ in 0..4 {
                        let mut row = h_flex().w_full().gap(px(GRID_GAP));
                        for _ in 0..cols {
                            row = row.child(skeleton::skeleton_tile(&p, tile_w, tile_h, phase));
                        }
                        layer = layer.child(row);
                    }
                }
            }
        }
        layer
    }

    /// 顶部动态上下文横幅：回收站常驻操作栏 / 已选筛选条件条（优先于收件箱提示） / 收件箱处理条
    fn render_top_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let is_clips = self.space == AppSpace::Clips;
        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };

        // 回收站横幅与条件条可以上下叠放；剪辑搜索栏展开时整体下移一行。
        let search_row = is_clips && self.search_open;
        let banner_top = if search_row { 92.0 } else { 52.0 };
        let mut rows = v_flex()
            .absolute()
            .top(px(banner_top))
            .left(px(pad_x))
            .right(px(pad_x))
            .gap(px(6.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let mut has_rows = false;

        // 1. 回收站常驻横幅
        if self.nav == NavSel::Trash {
            let sel_n = self.selection.len();
            let total_trash = self.items.len();
            let sel_ids = self.selection.clone();
            let sel_ids_purge = self.selection.clone();
            let all_ids: Vec<String> = self.items.iter().map(|i| i.id.clone()).collect();

            let mut right_actions = h_flex().gap(px(5.)).items_center().flex_shrink_0();
            if sel_n > 0 {
                let restore_hover = self.hover_value("trash-bar:restore-sel");
                let purge_hover = self.hover_value("trash-bar:purge-sel");
                right_actions = right_actions
                    .child(
                        text_button(
                            &p,
                            "trash-bar:restore-sel",
                            TextButtonKind::Primary,
                            restore_hover,
                        )
                        .h(px(24.))
                        .px(px(8.))
                        .text_size(px(11.5))
                        .cursor_pointer()
                        .child(format!("恢复({sel_n})"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "trash-bar:restore-sel",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::Restore(sel_ids.clone()));
                            this.show_notice(format!("已恢复 {sel_n} 项"));
                            cx.notify();
                        })),
                    )
                    .child(
                        text_button(
                            &p,
                            "trash-bar:purge-sel",
                            TextButtonKind::DangerSoft,
                            purge_hover,
                        )
                        .h(px(24.))
                        .px(px(8.))
                        .text_size(px(11.5))
                        .cursor_pointer()
                        .child("彻底删除")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "trash-bar:purge-sel",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_purge_dialog(sel_ids_purge.clone(), cx);
                        })),
                    );
            } else if total_trash > 0 {
                let all_hover = self.hover_value("trash-bar:restore-all");
                right_actions = right_actions.child(
                    text_button(
                        &p,
                        "trash-bar:restore-all",
                        TextButtonKind::Secondary,
                        all_hover,
                    )
                    .h(px(24.))
                    .px(px(8.))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .child("全部恢复")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("trash-bar:restore-all", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::Restore(all_ids.clone()));
                        this.show_notice("已恢复回收站全部条目".into());
                        cx.notify();
                    })),
                );
            }

            if total_trash > 0 {
                let empty_hover = self.hover_value("trash-bar:empty");
                right_actions = right_actions.child(
                    text_button(&p, "trash-bar:empty", TextButtonKind::DangerSoft, empty_hover)
                        .h(px(24.))
                        .px(px(8.))
                        .text_size(px(11.5))
                        .cursor_pointer()
                        .child("清空")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("trash-bar:empty", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_confirm_empty_trash_dialog(cx);
                        })),
                );
            }

            rows = rows.child(
                h_flex()
                    .w_full()
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(9.))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.divider)
                    .items_center()
                    .justify_between()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .text_ellipsis()
                            .child(if is_clips {
                                format!("回收站 · {total_trash} 项")
                            } else {
                                format!("回收站共 {total_trash} 项 · 右键或点右侧按钮可恢复与彻底删除")
                            }),
                    )
                    .child(right_actions),
            );
            has_rows = true;
        }

        // 2. 已选条件条（唯一）：搜索词 + 文件夹/标签/类型/颜色/格式/整理状态芯片。
        //    所有入口都写同一份 `conds`；清除只有一处（连同搜索词一起清空）。
        if self.has_active_filters() {
            let mut bar = h_flex()
                .w_full()
                .h(px(30.))
                .gap(px(6.))
                .items_center()
                .overflow_hidden();

            if !self.search_text.trim().is_empty() {
                let text = self.search_text.trim().to_string();
                bar = bar.child(
                    condition_chip(&p, "chip:search")
                        .child(icon_el(IconName::Search, 11., p.text_tertiary))
                        .child(format!("“{text}”"))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.clear_search(window, cx);
                        })),
                );
            }

            for folder_id in &self.conds.folders {
                let id = folder_id.clone();
                let name = self
                    .folders
                    .iter()
                    .find(|f| f.id == id)
                    .map(|f| f.name.clone())
                    .unwrap_or_else(|| id.clone());
                let tint = crate::folder_tint_for(&self.folders, &id);
                bar = bar.child(
                    condition_chip(&p, format!("chip:folder:{id}"))
                        .child(icon_el(IconName::Folder, 11., tint))
                        .child(name)
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.conds.toggle_folder(&id);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for tag in &self.conds.tags {
                let t = tag.clone();
                bar = bar.child(
                    condition_chip(&p, format!("chip:tag:{t}"))
                        .child(format!("#{t}"))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.conds.toggle_tag(&t);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for kind in &self.conds.kinds {
                let kind = *kind;
                let label = match kind {
                    ItemKind::Image => "图像",
                    ItemKind::Article => "剪藏",
                    ItemKind::Video => "视频",
                };
                bar = bar.child(
                    condition_chip(&p, format!("chip:kind:{label}"))
                        .child(icon_el(IconName::Type, 11., p.text_tertiary))
                        .child(label)
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.conds.toggle_kind(kind);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for hex in &self.conds.colors {
                let h = hex.clone();
                let sw = hex_to_hsla(&h);
                bar = bar.child(
                    condition_chip(&p, format!("chip:color:{h}"))
                        .px(px(8.))
                        .child(
                            div()
                                .w(px(10.))
                                .h(px(10.))
                                .rounded(px(5.))
                                .bg(sw)
                                .border_1()
                                .border_color(p.card_border),
                        )
                        .child(div().text_size(px(11.)).child(h.clone()))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.conds.toggle_color(&h);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for ext in &self.conds.exts {
                let e = ext.clone();
                bar = bar.child(
                    condition_chip(&p, format!("chip:ext:{e}"))
                        .text_size(px(11.))
                        .child(e.to_uppercase())
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.conds.toggle_ext(&e);
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            for (key_suffix, label, active, is_untagged) in [
                ("uncategorized", "未分类", self.conds.uncategorized, false),
                ("untagged", "未标签", self.conds.untagged, true),
            ] {
                if !active {
                    continue;
                }
                bar = bar.child(
                    condition_chip(&p, format!("chip:{key_suffix}"))
                        .child(label)
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if is_untagged {
                                this.conds.untagged = false;
                            } else {
                                this.conds.uncategorized = false;
                            }
                            this.request_query(true);
                            this.hist_push();
                            cx.notify();
                        })),
                );
            }

            #[allow(unused_mut)]
            let mut clear_btn = div()
                .id("chip:clear-all")
                .ml(px(2.))
                .px(px(6.))
                .h(px(22.))
                .rounded(px(11.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child("清除筛选")
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.clear_all_filters(window, cx);
                }));
            #[cfg(feature = "devtools")]
            {
                clear_btn = clear_btn.relative().child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.chip_clear_all.clone(),
                ));
            }
            bar = bar.child(clear_btn);

            rows = rows.child(bar);
            has_rows = true;
        }

        has_rows.then_some(rows)
    }

    pub fn render_row_range(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mode = self.view_mode;
        let cols = self.cols.max(1);
        let gap = GRID_GAP;
        let avail = self.avail_w;
        let total_rows = self.rows.len();
        let row_tile_h = (self.tile_scale * 0.84).clamp(130.0, 260.0).round();
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());

        if self.space == AppSpace::Clips {
            for row_ix in range {
                if row_ix == 0 || row_ix + 1 >= total_rows {
                    out.push(div().size_full().into_any_element());
                    continue;
                }
                let ix = row_ix - 1;
                let Some(item) = self.items.get(ix).cloned() else {
                    out.push(div().into_any_element());
                    continue;
                };
                out.push(self.clip_feed_card(ix, item, window, cx).into_any_element());
            }
            return out;
        }

        for row_ix in range {
            match mode {
                ViewMode::List => {
                    if row_ix == 0 || row_ix + 1 >= total_rows {
                        out.push(div().size_full().into_any_element());
                        continue;
                    }
                    let ix = row_ix - 1;
                    let Some(item) = self.items.get(ix).cloned() else {
                        out.push(div().into_any_element());
                        continue;
                    };
                    out.push(self.list_row(ix, item, window, cx).into_any_element());
                }
                ViewMode::Rows => {
                    if row_ix == 0 || row_ix + 1 >= total_rows {
                        out.push(div().size_full().into_any_element());
                        continue;
                    }
                    let data_row = row_ix - 1;
                    let start = data_row * cols;
                    if start >= self.items.len() {
                        out.push(div().into_any_element());
                        continue;
                    }
                    let end = (start + cols).min(self.items.len());
                    let mut row = h_flex()
                        .w(px(avail))
                        .gap(px(gap))
                        .items_start()
                        .h(px(row_tile_h + gap));
                    for ix in start..end {
                        let item = self.items[ix].clone();
                        // 固定外槽位：离场缩放只在槽内收，不会挤压/重叠右侧卡片。
                        row = row.child(
                            div()
                                .w(px(self.tile_w))
                                .h(px(row_tile_h))
                                .flex_shrink_0()
                                .child(self.tile(ix, &item, row_tile_h, window, cx)),
                        );
                    }
                    out.push(row.into_any_element());
                }
                ViewMode::Waterfall => {
                    let band_y = row_ix as f32 * MASONRY_BAND;
                    let band_h = self
                        .rows
                        .get(row_ix)
                        .map(|s| s.height.as_f32())
                        .unwrap_or(MASONRY_BAND);
                    let mut band = div().relative().w(px(avail)).h(px(band_h));
                    let bucket = self.mason_bands.get(row_ix).cloned().unwrap_or_default();
                    for c in bucket {
                        let Some(item) = self.items.get(c.ix).cloned() else {
                            continue;
                        };
                        band = band.child(
                            div()
                                .absolute()
                                .left(px(c.x))
                                .top(px(c.y - band_y))
                                .child(self.tile(c.ix, &item, c.h, window, cx)),
                        );
                    }
                    out.push(band.into_any_element());
                }
            }
        }
        out
    }

    /// 网页剪藏中栏：Cubox 风格紧凑大封面卡片（全出血大图 + 标题 + 来源时间，严格贴合槽位无多余留白）。
    fn clip_feed_card(
        &mut self,
        ix: usize,
        item: ItemSummary,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let id = item.id.clone();
        let key = format!("clipcard:{id}");
        let selected = self.selection.iter().any(|s| s == &id)
            || self
                .clip_reader
                .as_ref()
                .map(|c| c.id == id)
                .unwrap_or(false);
        let hover = self.hover_value(&key);
        let show_thumb = item.has_cover;
        let cover_h = Self::clip_cover_h(self.avail_w);
        let card_h = Self::clip_card_height(&item, self.avail_w);
        let thumb = if show_thumb {
            self.thumb_for(&id, 512)
        } else {
            None
        };
        let site = site_name(item.source_url.as_deref()).unwrap_or_else(|| "文章".into());
        let date_short = fmt_relative_date(item.added_at);
        let meta_line = format!("{site} · {date_short}");
        let drag_payload = self.make_drag_payload(&id);
        // 视频卡片四态所需快照：下载中 / 失败 / 已下载，均来自后台消息维护的界面态。
        let is_video = item.kind == ItemKind::Video;
        let video_ready = item.video_ready;
        let video_dl = self
            .video_dl
            .get(&id)
            .map(|dl| (dl.percent(), dl.phase, dl.cancelling, dl.downloaded, dl.total));
        let video_fail = self.video_dl_fail.contains_key(&id);
        let duration_text = (item.duration_ms > 0).then(|| {
            let total = item.duration_ms / 1000;
            let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
            if h > 0 {
                format!("{h}:{m:02}:{s:02}")
            } else {
                format!("{m}:{s:02}")
            }
        });
        let cover_bg = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let exit = self
            .card_exit
            .visual(&id, Instant::now())
            .unwrap_or(ExitVisual::NONE);
        let card_w = (self.avail_w * exit.scale).max(1.0);
        let exit_dx = (self.avail_w - card_w) * 0.5;

        // 剪藏卡片幽灵＝0.9× 小卡片（封面 + 两行标题 + 来源·时间），
        // 锚点与图库图片本体幽灵共用 drag_ghost_geometry。
        let drag_thumb = thumb.clone();
        let ghost_cache = self.image_cache.clone();
        let ghost_body_bg = p.raised;
        let ghost_border = p.card_border;
        let ghost_text = p.text;
        let ghost_muted = p.text_tertiary;
        let ghost_badge = p.badge;
        let ghost_shadow = hsla(0., 0., 0., if p.is_dark { 0.34 } else { 0.14 });
        let ghost_src_w = self.avail_w;
        let ghost_src_h = card_h;
        let ghost_cover_h = cover_h;
        let ghost_title = item.title.clone();
        let ghost_meta = meta_line.clone();

        let card_bg = if selected {
            alpha_mul(p.accent, if p.is_dark { 0.16 } else { 0.09 })
        } else if hover > 0.001 {
            mix(p.raised, p.hover, hover * 0.45)
        } else {
            p.raised
        };
        let card_border = if selected {
            p.accent
        } else {
            p.card_border
        };

        let mut card = v_flex()
            .id(key.clone())
            .w(px(card_w))
            .h(px((card_h * exit.scale).max(1.0)))
            .relative()
            .left(px(exit_dx))
            .top(px(exit.shift_y))
            .opacity(exit.opacity)
            .rounded(px(10.))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .when(!selected, |d| d.shadow(card_shadow(p.is_dark)))
            .overflow_hidden()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_mouse_down(ix, ev, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_right_click(ix, ev.position, window, cx);
                }),
            )
            .on_drag(drag_payload, move |drag, _offset, _, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(ghost_src_w, ghost_src_h);
                let cover_frac = crate::card_ghost_cover_frac(
                    show_thumb,
                    drag_thumb.is_some(),
                    ghost_cover_h,
                    ghost_src_h,
                );
                let ghost = crate::DragCardGhost {
                    w,
                    h,
                    pad_x,
                    pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    cover_frac,
                    thumb: drag_thumb.clone(),
                    body_bg: ghost_body_bg,
                    border: ghost_border,
                    text: ghost_text,
                    muted: ghost_muted,
                    badge: ghost_badge,
                    shadow: ghost_shadow,
                    title: ghost_title.clone(),
                    meta: ghost_meta.clone(),
                    count: drag.ids.len(),
                    image_cache: ghost_cache.clone(),
                };
                cx.new(move |_| ghost)
            });

        if show_thumb || is_video {
            let has_thumb = thumb.is_some();
            let mut cover = div()
                .w_full()
                .h(px(cover_h))
                .flex_shrink_0()
                .relative()
                // 仅占位色块需要底；缩略图就绪时去掉实底，避免圆角抗锯齿处渗出色边。
                .when(!has_thumb, |d| d.bg(cover_bg))
                .rounded_t(px(inner_border_radius(10.0, 1.0)))
                .overflow_hidden();
            if let Some(path) = thumb.clone() {
                cover = cover.child(
                    img(path.as_path())
                        .size_full()
                        .rounded_t(px(inner_border_radius(10.0, 1.0)))
                        .object_fit(ObjectFit::Cover),
                );
            } else if is_video {
                cover = cover.child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Video, 22., hsla(0., 0., 1., 0.55))),
                );
            }

            if is_video {
                // 左下角信息：下载中显示体量进度，其它状态显示时长 / 分辨率 / 体积。
                let mut chips: Vec<String> = Vec::new();
                if let Some((_, phase, cancelling, downloaded, total)) = video_dl {
                    chips.push(if cancelling {
                        "取消中".to_string()
                    } else if phase == "remux" {
                        format!(
                            "转码中 · {}",
                            crate::video_intake::bytes_label(downloaded)
                        )
                    } else {
                        match total {
                            Some(total) => format!(
                                "{} / {}",
                                crate::video_intake::bytes_label(downloaded),
                                crate::video_intake::bytes_label(total)
                            ),
                            None => format!(
                                "已下载 {}",
                                crate::video_intake::bytes_label(downloaded)
                            ),
                        }
                    });
                } else {
                    if let Some(text) = duration_text.clone() {
                        chips.push(text);
                    }
                    if video_fail {
                        chips.push("下载失败".to_string());
                    } else if video_ready {
                        if item.width > 0 && item.height > 0 {
                            chips.push(format!("{}×{}", item.width, item.height));
                        }
                        if item.bytes > 0 {
                            chips.push(crate::video_intake::bytes_label(item.bytes));
                        }
                    } else {
                        // 下载前必须给出体量预期：站点给了就用，拿不到就明确「大小未知」。
                        chips.push(match item.expected_bytes {
                            Some(bytes) => format!(
                                "预计 {}",
                                crate::video_intake::bytes_label(bytes)
                            ),
                            None => "大小未知".to_string(),
                        });
                    }
                }
                if !chips.is_empty() {
                    cover = cover.child(
                        h_flex()
                            .absolute()
                            .left(px(8.))
                            .bottom(px(8.))
                            .gap(px(4.))
                            .children(chips.into_iter().map(|text| {
                                div()
                                    .px(px(6.))
                                    .h(px(18.))
                                    .rounded(px(4.))
                                    .bg(hsla(0., 0., 0., 0.55))
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.5))
                                    .text_color(hsla(0., 0., 1., 0.92))
                                    .child(text)
                            })),
                    );
                }
                // 下载进度线：紧贴封面底边，不挤压布局。
                if let Some((Some(percent), _, _, _, _)) = video_dl {
                    cover = cover.child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .h(px(2.))
                            .w(relative(percent as f32 / 100.0))
                            .bg(p.accent),
                    );
                }

                let badge_base = || {
                    div()
                        .absolute()
                        .right(px(8.))
                        .bottom(px(8.))
                        .h(px(22.))
                        .min_w(px(22.))
                        .px(px(4.))
                        .rounded(px(6.))
                        .bg(hsla(0., 0., 0., 0.58))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(3.))
                };
                let stop_down = cx.listener(|_, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                });
                let badge = if let Some((percent, phase, cancelling, _, _)) = video_dl {
                    // 下载中：百分比胶囊，点击取消（不打开卡片）。
                    let label = if cancelling {
                        "取消中".to_string()
                    } else if phase == "remux" {
                        "转码".to_string()
                    } else {
                        match percent {
                            Some(value) => format!("{value}%"),
                            None => "下载中".to_string(),
                        }
                    };
                    let tip = if cancelling {
                        "正在取消下载…".to_string()
                    } else if phase == "remux" {
                        "下载完成，正在封装转码".to_string()
                    } else {
                        match percent {
                            Some(value) => format!("下载中 {value}% · 点击取消"),
                            None => "下载中 · 点击取消".to_string(),
                        }
                    };
                    let cancel_id = id.clone();
                    badge_base()
                        .id("clipvid:cancel")
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, stop_down)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.cancel_video_download(&cancel_id, cx);
                        }))
                        .tooltip(tip_bubble(tip, p))
                        .text_size(px(10.))
                        .text_color(hsla(0., 0., 1., 0.94))
                        .child(label)
                } else if video_fail {
                    // 失败：重试入口直接在卡片上。
                    let retry_id = id.clone();
                    badge_base()
                        .id("clipvid:retry")
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, stop_down)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.start_video_download(retry_id.clone(), cx);
                        }))
                        .tooltip(tip_bubble("上次下载失败 · 点击重试", p))
                        .child(icon_el(IconName::RefreshCw, 12., hsla(0., 0., 1., 0.94)))
                } else if video_ready {
                    // 已下载：播放标识；点卡片本身即进入阅读区播放。
                    badge_base()
                        .id("clipvid:ready")
                        .tooltip(tip_bubble("已下载，可离线播放 · 点击卡片播放", p))
                        .child(icon_el(IconName::Play, 11., hsla(0., 0., 1., 0.94)))
                } else {
                    // 未下载：手动下载入口。
                    let dl_id = id.clone();
                    let tip = match item.expected_bytes {
                        Some(bytes) => format!(
                            "下载视频（预计 {}）· 点击开始",
                            crate::video_intake::bytes_label(bytes)
                        ),
                        None => "下载视频（大小未知）· 点击开始".to_string(),
                    };
                    badge_base()
                        .id("clipvid:download")
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, stop_down)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.start_video_download(dl_id.clone(), cx);
                        }))
                        .tooltip(tip_bubble(tip, p))
                        .child(icon_el(IconName::Download, 12., hsla(0., 0., 1., 0.94)))
                };
                cover = cover.child(badge);
            }

            card = card.child(cover);
        }

        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .px(px(10.))
            .py(px(7.))
            .justify_between()
            .gap(px(3.));

        let mut top_text = v_flex().gap(px(2.));

        // 标题行
        top_text = top_text.child(
            div()
                .w_full()
                .text_size(px(12.5))
                .line_height(relative(1.34))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .line_clamp(2)
                .child(item.title.clone()),
        );

        // 无封面文章展示 2 行紧凑摘要
        if !show_thumb {
            if let Some(ex) = item.excerpt.as_deref().filter(|s| !s.trim().is_empty()) {
                top_text = top_text.child(
                    div()
                        .text_size(px(11.))
                        .line_height(relative(1.38))
                        .text_color(p.text_secondary)
                        .line_clamp(2)
                        .child(ex.to_string()),
                );
            }
        }

        body = body.child(top_text);

        // 底行：站点图标 · 站点 · 相对时间 + 高亮数徽标（保持干净，无星标杂项）
        let site_row = site_row_icon(item.site_icon.as_deref());
        body = body.child(
            h_flex()
                .gap(px(6.))
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .gap(px(4.))
                        .items_center()
                        .min_w(px(0.))
                        .flex_1()
                        .child(site_row_icon_el(site_row, &p))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.text_tertiary)
                                .text_ellipsis()
                                .child(meta_line),
                        ),
                )
                .when(item.highlight_count > 0, |d| {
                    d.child(
                        h_flex()
                            .px(px(5.))
                            .h(px(16.))
                            .gap(px(2.))
                            .rounded(px(4.))
                            .bg(alpha_mul(rgb(0xFACC15).into(), 0.22))
                            .items_center()
                            .flex_shrink_0()
                            .child(icon_el(IconName::Highlighter, 9.5, rgb(0xB45309).into()))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(0xB45309))
                                    .child(item.highlight_count.to_string()),
                            ),
                    )
                }),
        );

        card = card.child(body);
        #[cfg(feature = "devtools")]
        if ix == 0 {
            card = card.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.clip_card_first.clone(),
            ));
        }
        div().w_full().pb(px(CLIP_CARD_GAP)).child(card)
    }

    fn card_fade(&mut self, id: &str) -> f32 {
        if self.thumb_faded.contains(id) {
            1.0
        } else {
            *self.thumb_fade.entry(id.to_string()).or_insert(0.0)
        }
    }

    fn make_drag_payload(&self, id: &str) -> DragItems {
        if self.selection.len() > 1 && self.selection.iter().any(|s| s == id) {
            DragItems {
                ids: self.selection.clone(),
            }
        } else {
            DragItems {
                ids: vec![id.to_string()],
            }
        }
    }

    fn tile(
        &mut self,
        ix: usize,
        item: &ItemSummary,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let id = item.id.clone();
        let key = format!("tile:{id}");
        let selected = self.selection.iter().any(|s| s == &id);
        let hover = self.hover_value(&key);
        let fade = self.card_fade(&id);

        // 安全读取色板（修复全透明 PNG 色板为空时直接 Panic 的致命 Bug）
        let base = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let second = item
            .palette
            .get(1)
            .map(|c| hex_to_hsla(c))
            .unwrap_or(base);
        let placeholder_bg = mix(base, second, 0.25);

        let size_text = format!("{}×{}", item.width, item.height);
        let thumb = self.thumb_for(&id, 512);
        let drag_payload = self.make_drag_payload(&id);
        let drag_thumb = thumb.clone();
        let ghost_cache = self.image_cache.clone();
        let drag_bg = placeholder_bg;
        let drag_border = p.card_border;
        let drag_badge = p.badge;
        let drag_w = self.tile_w;
        let drag_h = height;
        let _ = window;

        // 卡片统一 RADIUS_CARD(12)：选中态外框 12 − 2px 描边 − 2.5px 垫 ≈ 8；
        // 普通态内层紧贴 1px 边框，用精确内圆角避免抗锯齿白角渗边。
        let inner_radius = if selected {
            8.0
        } else {
            crate::palette::RADIUS_CARD
        };
        let media_radius = if selected {
            inner_radius
        } else {
            inner_border_radius(crate::palette::RADIUS_CARD, 1.0)
        };
        let is_article = item.kind == ItemKind::Article;
        let article_meta = if is_article {
            self.article_meta_for(&id)
        } else {
            None
        };
        let base_inner = if is_article {
            // 文章卡：封面（有则用）+ 底部标题两行截断与来源行；尺寸与图片卡一致。
            // 一律使用 512 静态缩略图：绝不把 cover.gif 等动图原图喂进列表解码（数百帧会吃 GB 内存）。
            let has_cover = article_meta
                .as_ref()
                .and_then(|m| m.cover.as_ref())
                .is_some();
            let cover = if has_cover { thumb.clone() } else { None };
            let mut meta_parts: Vec<String> = Vec::new();
            if let Some(m) = &article_meta {
                if let Some(site) = site_name(m.source_url.as_deref()) {
                    meta_parts.push(site);
                }
                if let Some(author) = m.author.as_deref().map(str::trim).filter(|s| !s.is_empty())
                {
                    meta_parts.push(author.to_string());
                }
                if m.reading_min > 0 {
                    meta_parts.push(format!("{} 分钟", m.reading_min));
                }
            }
            let mut meta_text = meta_parts.join(" · ");
            if meta_text.is_empty() {
                meta_text = "文章".to_string();
            }
            div()
                .relative()
                .size_full()
                .rounded(px(inner_radius))
                .when(!has_cover, |d| d.bg(placeholder_bg))
                .when(!selected, |d| d.border_1().border_color(p.card_border))
                .overflow_hidden()
                .children(cover.map(|path| {
                    img(path)
                        .size_full()
                        .rounded(px(media_radius))
                        .object_fit(ObjectFit::Cover)
                }))
                .child(
                    div()
                        .absolute()
                        .bottom(px(0.))
                        .left(px(0.))
                        .right(px(0.))
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .rounded_b(px(media_radius))
                        .when(has_cover, |d| d.bg(hsla(0., 0., 0., 0.52)))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_TITLE_M))
                                .font_weight(FontWeight::SEMIBOLD)
                                .line_height(relative(metrics::LH_OBJECT))
                                .line_clamp(2)
                                .text_color(if has_cover { white() } else { p.text })
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(if has_cover {
                                    hsla(0., 0., 1., 0.72)
                                } else {
                                    p.text_tertiary
                                })
                                .text_ellipsis()
                                .child(meta_text),
                        ),
                )
        } else {
            div()
                .relative()
                .size_full()
                .rounded(px(inner_radius))
                .when(thumb.is_none(), |d| d.bg(placeholder_bg))
                .when(!selected, |d| d.border_1().border_color(p.card_border))
                .overflow_hidden()
                .children(thumb.map(|path| {
                    img(path.as_path())
                        .size_full()
                        .rounded(px(media_radius))
                        .object_fit(ObjectFit::Cover)
                }))
        };
        let inner = base_inner
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .w(px(20.))
                        .h(px(20.))
                        .rounded(px(10.))
                        .bg(p.accent)
                        .border_1()
                        .border_color(hsla(0., 0., 1., 0.9))
                        .flex()
                        .items_center()
                        .justify_center()
                        .shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.16),
                            offset: point(px(0.), px(2.)),
                            blur_radius: px(6.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .child(icon_el(IconName::Check, metrics::ICON_INLINE, white())),
                )
            })
            .when(hover > 0.02 && !is_article, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(7.))
                        .right(px(7.))
                        .h(px(18.))
                        .px(px(6.))
                        .rounded(px(6.))
                        .bg(p.badge)
                        .opacity(hover * 0.92)
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_BADGE))
                                .text_color(hsla(0., 0., 1., 0.92))
                                .child(size_text),
                        ),
                )
            });

        let hover_shadow_a = if p.is_dark { 0.32 } else { 0.11 };
        let exit = self
            .card_exit
            .visual(&id, Instant::now())
            .unwrap_or(ExitVisual::NONE);
        let exit_w = (self.tile_w * exit.scale).max(1.0);
        let exit_h = (height * exit.scale).max(1.0);
        let exit_dx = (self.tile_w - exit_w) * 0.5;
        let mut tile = div()
            .id(format!("tile-{id}"))
            .relative()
            .w(px(exit_w))
            .h(px(exit_h))
            .left(px(exit_dx))
            .top(px(exit.shift_y))
            .rounded(px(crate::palette::RADIUS_CARD))
            .when(selected, |d| {
                d.bg(p.canvas)
                    .p(px(2.5))
                    .border_2()
                    .border_color(p.accent)
            })
            .opacity(fade * exit.opacity)
            .when(hover > 0.01 && !selected, |d| {
                d.shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., hover_shadow_a * hover),
                    offset: point(px(0.), px(6.)),
                    blur_radius: px(20.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
            .cursor_pointer()
            .child(inner)
            .on_drag(drag_payload, move |d, _offset, _, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(drag_w, drag_h);
                cx.new(|_| DragThumbGhost {
                    w,
                    h,
                    pad_x,
                    pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    thumb: drag_thumb.clone(),
                    bg: drag_bg,
                    border: drag_border,
                    badge: drag_badge,
                    count: d.ids.len(),
                    image_cache: ghost_cache.clone(),
                })
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    if this.space == AppSpace::Gallery {
                        if *h {
                            this.hovered_gallery_item = Some(ix);
                        } else if this.hovered_gallery_item == Some(ix) {
                            this.hovered_gallery_item = None;
                        }
                    }
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_mouse_down(ix, ev, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_right_click(ix, ev.position, window, cx);
                }),
            );
        #[cfg(feature = "devtools")]
        if ix == 0 {
            tile = tile.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.gallery_tile_first.clone(),
            ));
        }
        tile
    }

    fn list_row(
        &mut self,
        ix: usize,
        item: ItemSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let id = item.id.clone();
        let key = format!("row:{id}");
        let selected = self.selection.iter().any(|s| s == &id);
        let hover = self.hover_value(&key);
        let bg = if selected {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        let thumb_color = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let thumb = self.thumb_for(&id, 512);
        let drag_payload = self.make_drag_payload(&id);
        let drag_thumb = thumb.clone();
        let ghost_cache = self.image_cache.clone();
        let drag_bg = thumb_color;
        let drag_border = p.card_border;
        let drag_badge = p.badge;
        let dims_label = if item.kind == ItemKind::Article {
            match self.article_meta_for(&id) {
                Some(meta) if meta.reading_min > 0 => format!("文章 · {} 分钟", meta.reading_min),
                _ => "文章".to_string(),
            }
        } else {
            format!("{} × {}", item.width, item.height)
        };
        let _ = window;

        let exit = self
            .card_exit
            .visual(&id, Instant::now())
            .unwrap_or(ExitVisual::NONE);
        h_flex()
            .id(format!("listrow-{id}"))
            .relative()
            .top(px(exit.shift_y))
            .opacity(exit.opacity)
            .w_full()
            .h(px(46.))
            .px(px(10.))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .gap(px(12.))
            .items_center()
            .bg(bg)
            .cursor_pointer()
            .child(
                div()
                    .w(px(34.))
                    .h(px(34.))
                    .rounded(px(6.))
                    .when(thumb.is_none(), |d| d.bg(thumb_color))
                    .border_1()
                    .border_color(p.card_border)
                    .overflow_hidden()
                    .children(thumb.map(|path| {
                        img(path.as_path())
                            .size_full()
                            .rounded(px(inner_border_radius(6.0, 1.0)))
                            .object_fit(ObjectFit::Cover)
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                    .text_color(p.text)
                    .text_ellipsis()
                    .child(item.title.clone()),
            )
            .child(
                div()
                    .w(px(104.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(dims_label),
            )
            .child(
                div()
                    .w(px(76.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(fmt_size(item.bytes)),
            )
            .child(
                div()
                    .w(px(88.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(fmt_date_cn(item.added_at)),
            )
            .on_drag(drag_payload, move |d, _offset, _, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(34., 34.);
                cx.new(|_| DragThumbGhost {
                    w,
                    h,
                    // 34px 缩略图在 46px 行内垂直居中（上下各 6），左内边距 10。
                    pad_x: 10. + pad_x,
                    pad_y: 6. + pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    thumb: drag_thumb.clone(),
                    bg: drag_bg,
                    border: drag_border,
                    badge: drag_badge,
                    count: d.ids.len(),
                    image_cache: ghost_cache.clone(),
                })
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    if this.space == AppSpace::Gallery {
                        if *h {
                            this.hovered_gallery_item = Some(ix);
                        } else if this.hovered_gallery_item == Some(ix) {
                            this.hovered_gallery_item = None;
                        }
                    }
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_mouse_down(ix, ev, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_tile_right_click(ix, ev.position, window, cx);
                }),
            )
    }

    // ---------- 窗口根层轻提示与弹层（绝不被窄栏 overflow_hidden 裁切） ----------

    pub fn render_root_toasts(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let mut out: Vec<AnyElement> = Vec::new();

        if let Some((hint, _)) = &self.import_hint {
            let hint = hint.clone();
            let toast_w = 340.0f32.min((self.viewport_w - 32.0).max(200.0));
            let left = ((self.viewport_w - toast_w) * 0.5).max(16.0);
            out.push(
                div()
                    .absolute()
                    .top(px(58.))
                    .left(px(left))
                    .w(px(toast_w))
                    .h(px(30.))
                    .px(px(14.))
                    .rounded(px(15.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .shadow(popup_shadow(p.is_dark))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .text_ellipsis()
                            .child(hint),
                    )
                    .into_any_element(),
            );
        }

        if let Some(undo) = &self.undo_trash {
            let count = undo.ids.len();
            let undo_w = 248.0f32;
            let undo_left = ((self.viewport_w - undo_w) * 0.5).max(16.0);
            let bottom_y = if self.space == AppSpace::Gallery {
                58.0
            } else {
                20.0
            };
            let hover = self.hover_value("toast:undo");
            out.push(
                h_flex()
                    .absolute()
                    .bottom(px(bottom_y))
                    .left(px(undo_left))
                    .w(px(undo_w))
                    .h(px(34.))
                    .px(px(12.))
                    .rounded(px(17.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .shadow(popup_shadow(p.is_dark))
                    .occlude()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(format!("已移入回收站（{count} 项）")),
                    )
                    .child(
                        text_button(&p, "toast:undo", TextButtonKind::AccentSoft, hover)
                            .h(px(28.))
                            .px(px(10.))
                            .cursor_pointer()
                            .child("撤销")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("toast:undo", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.undo_last_trash(cx);
                            })),
                    )
                    .into_any_element(),
            );
        }

        out
    }

    pub fn render_root_popup(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let kind = self.popup?;
        let p = self.palette;
        let now = Instant::now();
        let prog = self.popup_anim.value(now);
        let frame = overlay_frame(prog);
        let is_gallery = self.space == AppSpace::Gallery;
        let panel_w = match kind {
            PopupKind::ImportMenu => menu_metrics::WIDTH,
            PopupKind::Filter => {
                if is_gallery {
                    268.0
                } else {
                    menu_metrics::WIDTH
                }
            }
            PopupKind::ReaderMore => menu_metrics::WIDTH,
            PopupKind::ReaderShare => 248.0,
        };
        let is_reader_menu = matches!(kind, PopupKind::ReaderMore | PopupKind::ReaderShare);
        let top_y = if is_reader_menu { 54.0 } else { 48.0 };
        // 只有预估内容超过可用高度才限高滚动；短弹层保持自然高度，绝不留白。
        // 上限给足（720），让图库筛选这类中长弹层在常见窗口高度下完整展开；
        // 真正超高时由 MenuPanel 在保留圆角外壳的前提下滚动内容。
        let max_h = (self.viewport_h - top_y - metrics::SPACE_16)
            .min(720.0)
            .max(80.0);
        let mut menu = menu_panel("pop-panel", panel_w);
        menu.set_max_height(Some(max_h));

        match kind {
            PopupKind::Filter => {
                let sorts: &[(Sort, &str)] = if is_gallery {
                    &[
                        (Sort::AddedDesc, "最近添加"),
                        (Sort::AddedAsc, "最早添加"),
                        (Sort::TitleAsc, "标题 A → Z"),
                        (Sort::TitleDesc, "标题 Z → A"),
                        (Sort::SizeDesc, "文件从大到小"),
                        (Sort::SizeAsc, "文件从小到大"),
                    ]
                } else {
                    &[
                        (Sort::AddedDesc, "最近添加"),
                        (Sort::AddedAsc, "最早添加"),
                        (Sort::TitleAsc, "标题 A → Z"),
                        (Sort::TitleDesc, "标题 Z → A"),
                    ]
                };
                menu.block();
                menu.push(menu_section("排序方式", &p), menu_metrics::SECTION_H);
                for &(s, label) in sorts {
                    let active = self.sort == s;
                    let key = format!("pop:sort:{s:?}");
                    let hover = self.hover_value(&key);
                    let row = menu_choice_item(&key, label, active, &p, hover, cx).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.sort = s;
                            // 排序是独立偏好：只改排序（不动侧栏/窗口）也要立刻落盘。
                            this.save_preferences();
                            this.request_query(true);
                            this.hist_push();
                            this.restart_view_fade();
                            cx.notify();
                        }),
                    );
                    menu.push(row, menu_metrics::ROW_H);
                }

                let avail_w =
                    (panel_w - menu_metrics::PANEL_PAD * 2.0 - metrics::SPACE_8).max(80.0);
                // 整理状态：未分类（无文件夹）/ 未标签（无标签），可同时勾选取交集。
                // 它们是普通条件芯片，不再依赖「全部」导航，条件条上可直接移除。
                {
                    menu.block();
                    menu.push(menu_section("整理状态", &p), menu_metrics::SECTION_H);
                    let mut state_row = h_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_4))
                        .flex_wrap()
                        .flex_shrink_0();
                    let mut widths = Vec::new();
                    for (key_suffix, label, active, flag) in [
                        ("uncategorized", "未分类", self.conds.uncategorized, 0u8),
                        ("untagged", "未标签", self.conds.untagged, 1u8),
                    ] {
                        let key = format!("pop:state:{key_suffix}");
                        let hover = self.hover_value(&key);
                        widths.push(est_text_width(label, 11.5) + metrics::SPACE_20);
                        state_row = state_row.child(
                            filter_chip_shell(&key, active, hover, &p)
                                .child(label)
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if flag == 0 {
                                        this.conds.uncategorized = !this.conds.uncategorized;
                                    } else {
                                        this.conds.untagged = !this.conds.untagged;
                                    }
                                    this.request_query(true);
                                    this.hist_push();
                                    cx.notify();
                                })),
                        );
                    }
                    let h =
                        wrapped_height(widths, avail_w, 24.0, metrics::SPACE_4, metrics::SPACE_4);
                    menu.push(state_row, h);
                }
                // 类型：仅当当前空间实际存在多种类型时出现（视频类目接入后自动生效）；
                // 类型与空间一一对应的今天不渲染，避免出现无效果的假控件。
                {
                    let mut kinds: Vec<ItemKind> = self.conds.kinds.clone();
                    for item in self.items.iter() {
                        if !kinds.contains(&item.kind) {
                            kinds.push(item.kind);
                        }
                    }
                    // 有已选类型芯片时也保持露出（否则收窄后无法在弹层里取消）。
                    if kinds.len() >= 2 || !self.conds.kinds.is_empty() {
                        menu.block();
                        menu.push(menu_section("类型", &p), menu_metrics::SECTION_H);
                        let mut kind_row = h_flex()
                            .px(px(metrics::SPACE_4))
                            .gap(px(metrics::SPACE_4))
                            .flex_wrap()
                            .flex_shrink_0();
                        let mut widths = Vec::new();
                        for (kind, label) in [
                            (ItemKind::Image, "图像"),
                            (ItemKind::Article, "剪藏"),
                            (ItemKind::Video, "视频"),
                        ] {
                            let active = self.conds.kinds.contains(&kind);
                            let key = format!("pop:kind:{label}");
                            let hover = self.hover_value(&key);
                            widths.push(est_text_width(label, 11.5) + metrics::SPACE_20);
                            kind_row = kind_row.child(
                                filter_chip_shell(&key, active, hover, &p)
                                    .child(label)
                                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.conds.toggle_kind(kind);
                                        this.request_query(true);
                                        this.hist_push();
                                        cx.notify();
                                    })),
                            );
                        }
                        let h = wrapped_height(
                            widths,
                            avail_w,
                            24.0,
                            metrics::SPACE_4,
                            metrics::SPACE_4,
                        );
                        menu.push(kind_row, h);
                    }
                }
                if !self.tags.is_empty() {
                    menu.block();
                    menu.push(menu_section("标签筛选", &p), menu_metrics::SECTION_H);
                    let mut chip_widths = Vec::new();
                    let mut tag_wrap = h_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_4))
                        .flex_wrap()
                        .flex_shrink_0();
                    for tc in self.tags.iter().take(24) {
                        let name = tc.name.clone();
                        let active = self.conds.has_tag(&name);
                        let key = format!("pop:tag:{name}");
                        let hover = self.hover_value(&key);
                        chip_widths.push(
                            est_text_width(&format!("#{name}"), 11.5) + metrics::SPACE_20,
                        );
                        tag_wrap = tag_wrap.child(
                            filter_chip_shell(&key, active, hover, &p)
                                .child(format!("#{name}"))
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.conds.toggle_tag(&name);
                                    this.request_query(true);
                                    this.hist_push();
                                    cx.notify();
                                })),
                        );
                    }
                    let h = wrapped_height(
                        chip_widths,
                        avail_w,
                        24.0,
                        metrics::SPACE_4,
                        metrics::SPACE_4,
                    );
                    menu.push(tag_wrap, h);
                }

                if is_gallery {
                    menu.block();
                    menu.push(menu_section("主色（12 色）", &p), menu_metrics::SECTION_H);
                    // 固定 6 列 × 2 行网格：每格等宽、色块居中，两行严格对齐。
                    let cell_w = color_cell_width(avail_w);
                    let mut color_grid = v_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_6))
                        .flex_shrink_0();
                    for chunk in POPUP_COLORS.chunks(POPUP_COLOR_COLS) {
                        let mut row = h_flex().h(px(24.)).flex_shrink_0();
                        for (hex, _) in chunk {
                            let active = self.conds.colors.iter().any(|c| c == hex);
                            let key = format!("pop:color:{hex}");
                            let hover = self.hover_value(&key);
                            let swatch = hex_to_hsla(hex);
                            let hex = hex.to_string();
                            row = row.child(
                                div().w(px(cell_w)).h_full().flex().justify_center().child(
                                    div()
                                        .id(key.clone())
                                        .w(px(24.))
                                        .h(px(24.))
                                        .rounded(px(12.))
                                        .p(px(metrics::SPACE_2))
                                        .border_2()
                                        .border_color(if active {
                                            p.text
                                        } else if hover > 0.01 {
                                            alpha_mul(p.text_tertiary, 0.5 * hover)
                                        } else {
                                            transparent()
                                        })
                                        .cursor_pointer()
                                        .child(
                                            div()
                                                .size_full()
                                                .rounded(px(10.))
                                                .bg(swatch)
                                                .border_1()
                                                .border_color(p.card_border),
                                        )
                                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.conds.toggle_color(&hex);
                                                this.request_query(true);
                                                this.hist_push();
                                                cx.notify();
                                            },
                                        )),
                                ),
                            );
                        }
                        color_grid = color_grid.child(row);
                    }
                    let rows = POPUP_COLORS.len().div_ceil(POPUP_COLOR_COLS);
                    let h = list_natural_height(rows, 24.0, metrics::SPACE_6);
                    menu.push(color_grid, h);
                    menu.push(menu_section("格式", &p), menu_metrics::SECTION_H);
                    let mut ext_row = h_flex()
                        .px(px(metrics::SPACE_4))
                        .gap(px(metrics::SPACE_4))
                        .flex_wrap()
                        .flex_shrink_0();
                    let mut ext_widths = Vec::new();
                    for ext in POPUP_EXTS.iter() {
                        let active = self.conds.exts.iter().any(|e| e == ext);
                        let key = format!("pop:ext:{ext}");
                        let hover = self.hover_value(&key);
                        let ext = ext.to_string();
                        ext_widths.push(
                            est_text_width(&ext.to_uppercase(), 11.5) + metrics::SPACE_20,
                        );
                        ext_row = ext_row.child(
                            filter_chip_shell(&key, active, hover, &p)
                                .child(ext.to_uppercase())
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.conds.toggle_ext(&ext);
                                    this.request_query(true);
                                    this.hist_push();
                                    cx.notify();
                                })),
                        );
                    }
                    let h = wrapped_height(
                        ext_widths,
                        avail_w,
                        24.0,
                        metrics::SPACE_4,
                        metrics::SPACE_4,
                    );
                    menu.push(ext_row, h);
                }

            }
            PopupKind::ImportMenu => {
                menu.block();
                if let Some(fid) = self.current_folder_id() {
                    let fname = self
                        .folders
                        .iter()
                        .find(|f| f.id == fid)
                        .map(|f| f.name.clone())
                        .unwrap_or_default();
                    if !fname.is_empty() {
                        menu.push(
                            menu_section(format!("将自动归入「{fname}」"), &p),
                            menu_metrics::SECTION_H,
                        );
                    }
                }
                {
                    let key = String::from("pop:import:paste");
                    let hover = self.hover_value(&key);
                    let row = menu_item(
                        &key,
                        IconName::ClipboardPaste,
                        "从剪贴板粘贴",
                        None,
                        false,
                        &p,
                        hover,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_popup();
                        let folder = this.current_folder_id();
                        this.import_from_clipboard(folder, cx);
                        cx.notify();
                    }));
                    menu.push(row, menu_metrics::ROW_H);
                }
                let items = [("导入图片文件…", true), ("导入文件夹…", false)];
                for (label, files) in items {
                    let key = format!("pop:import:{files}");
                    let hover = self.hover_value(&key);
                    let row = menu_item(
                        &key,
                        if files {
                            IconName::FileImage
                        } else {
                            IconName::FolderOpen
                        },
                        label,
                        None,
                        false,
                        &p,
                        hover,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| {
                            this.close_popup();
                            let target_folder = this.current_folder_id();
                            cx.spawn(async move |this, cx| {
                                let picked: Vec<std::path::PathBuf> = if files {
                                    rfd::AsyncFileDialog::new()
                                        .set_title("选择要导入的图片")
                                        .add_filter(
                                            "图片",
                                            &[
                                                "jpg", "jpeg", "png", "webp", "gif", "bmp",
                                                "tif", "tiff", "ico", "svg",
                                            ],
                                        )
                                        .pick_files()
                                        .await
                                        .map(|handles| {
                                            handles
                                                .into_iter()
                                                .map(|h| h.path().to_path_buf())
                                                .collect()
                                        })
                                        .unwrap_or_default()
                                } else {
                                    rfd::AsyncFileDialog::new()
                                        .set_title("选择要导入的文件夹（递归）")
                                        .pick_folder()
                                        .await
                                        .map(|h| vec![h.path().to_path_buf()])
                                        .unwrap_or_default()
                                };
                                if !picked.is_empty() {
                                    let _ = this.update(cx, |this, cx| {
                                        this.start_import_into(
                                            vec![crate::api::ImportSource::Paths(picked)],
                                            target_folder,
                                        );
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                        },
                    ));
                    menu.push(row, menu_metrics::ROW_H);
                }
            }
            PopupKind::ReaderMore => {
                menu.block();
                let clip = self.clip_reader.as_ref();
                let snapshot = clip.and_then(|c| c.snapshot.clone());
                for entry in reader_more_entries(snapshot.is_some()) {
                    let (key, icon, label) = match entry {
                        ReaderMoreEntry::Snapshot => {
                            ("pop:reader:snapshot", IconName::Globe, "打开离线网页快照")
                        }
                        ReaderMoreEntry::CopyMarkdown => {
                            ("pop:reader:copy-md", IconName::Copy, "复制 Markdown")
                        }
                        ReaderMoreEntry::CopyHtml => {
                            ("pop:reader:copy-html", IconName::ClipboardPaste, "复制 HTML")
                        }
                    };
                    let hover = self.hover_value(key);
                    let row = menu_item(key, icon, label, None, false, &p, hover, cx);
                    let row = match entry {
                        ReaderMoreEntry::Snapshot => {
                            let Some(path) = snapshot.clone() else {
                                continue;
                            };
                            row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.close_popup();
                                this.bg.send(Job::OpenPath(path.clone()));
                                this.show_notice("已在浏览器打开离线快照".into());
                                cx.notify();
                            }))
                        }
                        ReaderMoreEntry::CopyMarkdown => {
                            row.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_popup();
                                this.clip_reader_copy_markdown(cx);
                            }))
                        }
                        ReaderMoreEntry::CopyHtml => {
                            row.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_popup();
                                this.clip_reader_copy_html(cx);
                            }))
                        }
                    };
                    menu.push(row, menu_metrics::ROW_H);
                }
            }
            PopupKind::ReaderShare => {
                menu.block();
                menu.push(menu_section("导出与分享", &p), menu_metrics::SECTION_H);
                {
                    let key = String::from("pop:share:quiet");
                    let hover = self.hover_value(&key);
                    let id = self.clip_reader.as_ref().map(|c| c.id.clone());
                    let linked = self
                        .clip_reader
                        .as_ref()
                        .and_then(|c| c.item.as_ref())
                        .and_then(|item| item.quiet_doc.clone());
                    let (title, subtitle) = match &linked {
                        Some(_) => ("已在 Quiet 中", "打开 Quiet 文档 · 解除关联"),
                        None if self.quiet_cli_missing => {
                            ("导出到 Quiet", "未检测到 Quiet 命令行 · 点击查看指引")
                        }
                        None => ("导出到 Quiet", "富文本文档 · 本地知识库"),
                    };
                    let row = div()
                        .id(key.clone())
                        .h(px(40.))
                        .flex_shrink_0()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .rounded(px(menu_metrics::ROW_RADIUS))
                        .bg(alpha_mul(p.hover, hover))
                        .flex()
                        .items_center()
                        .gap(px(menu_metrics::ROW_PAD_X))
                        .cursor_pointer()
                        .child(icon_el(IconName::Send, menu_metrics::ICON, p.accent))
                        .child(
                            v_flex()
                                .gap(px(metrics::SPACE_2))
                                .child(
                                    div()
                                        .text_size(px(menu_metrics::FONT))
                                        .text_color(p.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.text_tertiary)
                                        .child(subtitle),
                                ),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.close_popup();
                                if let Some(id) = id.clone() {
                                    this.open_quiet_export_dialog(vec![id], window, cx);
                                }
                                cx.notify();
                            },
                        ));
                    menu.push(row, 40.0);
                    // 已关联：追加 Quiet 版本历史入口（只读快照列表）。
                    if linked.is_some() {
                        if let Some(id) = self.clip_reader.as_ref().map(|c| c.id.clone()) {
                            let key = "pop:share:quiet-versions".to_string();
                            let hover = self.hover_value(&key);
                            let row = div()
                                .id(key.clone())
                                .h(px(40.))
                                .flex_shrink_0()
                                .px(px(menu_metrics::ROW_PAD_X))
                                .rounded(px(menu_metrics::ROW_RADIUS))
                                .bg(alpha_mul(p.hover, hover))
                                .flex()
                                .items_center()
                                .gap(px(menu_metrics::ROW_PAD_X))
                                .cursor_pointer()
                                .child(icon_el(
                                    IconName::FileClock,
                                    menu_metrics::ICON,
                                    p.text_secondary,
                                ))
                                .child(
                                    v_flex()
                                        .gap(px(metrics::SPACE_2))
                                        .child(
                                            div()
                                                .text_size(px(menu_metrics::FONT))
                                                .text_color(p.text)
                                                .child("Quiet 版本历史"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(p.text_tertiary)
                                                .child("查看 Quiet 正文快照"),
                                        ),
                                )
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.close_popup();
                                    this.open_quiet_versions(id.clone(), cx);
                                    cx.notify();
                                }));
                            menu.push(row, 40.0);
                        }
                    }
                }
                menu.block();
                for (key, icon, label, html) in [
                    ("pop:share:md", IconName::Copy, "复制 Markdown", false),
                    ("pop:share:html", IconName::ClipboardPaste, "复制 HTML", true),
                ] {
                    let hover = self.hover_value(key);
                    let row = menu_item(key, icon, label, None, false, &p, hover, cx).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_popup();
                            if html {
                                this.clip_reader_copy_html(cx);
                            } else {
                                this.clip_reader_copy_markdown(cx);
                            }
                        }),
                    );
                    menu.push(row, menu_metrics::ROW_H);
                }
                menu.block();
                menu.push(
                    menu_section("更多目标（即将支持）", &p),
                    menu_metrics::SECTION_H,
                );
                for (label, icon) in [
                    ("Notion（敬请期待）", IconName::FileImage),
                    ("Readwise（敬请期待）", IconName::BookOpen),
                ] {
                    menu.push(
                        h_flex()
                            .flex_shrink_0()
                            .h(px(menu_metrics::ROW_H))
                            .px(px(menu_metrics::ROW_PAD_X))
                            .gap(px(metrics::SPACE_8))
                            .items_center()
                            .text_size(px(menu_metrics::FONT))
                            .text_color(p.text_tertiary)
                            .child(icon_el(icon, menu_metrics::ICON, alpha_mul(p.text_tertiary, 0.75)))
                            .child(label),
                        menu_metrics::ROW_H,
                    );
                }
            }
        }

        // 窗口根层定位：按触发按钮的全局 X 坐标锚定并夹紧到窗口可见区内，永不被窄中栏裁切
        let sb = if self.space == AppSpace::Clips && self.clip_focus_mode {
            0.0
        } else {
            self.sidebar_spring.value.max(0.0)
        };
        let insp = self.inspector_spring.value.max(0.0);
        let desired_x = if self.popup_anchor_left {
            12.0
        } else if is_reader_menu {
            // 与触发按钮右缘对齐：分享按钮比「···」向左多让 2 个 34px 槽位。
            let controls = if cfg!(target_os = "macos") {
                14.0
            } else {
                14.0 + crate::WINDOW_CONTROLS_W
            };
            let share_offset = if matches!(kind, PopupKind::ReaderShare) {
                68.0
            } else {
                0.0
            };
            self.viewport_w - insp - panel_w - (controls + share_offset)
        } else if is_gallery {
            self.viewport_w - insp - panel_w - 16.0
        } else {
            sb + self.content_w - panel_w - 10.0
        };
        let x = desired_x.clamp(10.0, (self.viewport_w - panel_w - 10.0).max(10.0));

        let card = menu.render(&p);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_popup();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(top_y))
                        .mt(px(frame.translate_y))
                        .opacity(frame.alpha)
                        .child(card),
                ),
        )
    }
}

fn fmt_relative_date(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(dt) = Local.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    let now = Local::now();
    let days = (now.date_naive() - dt.date_naive()).num_days();
    if days <= 0 {
        dt.format("%H:%M").to_string()
    } else if days == 1 {
        "昨天".to_string()
    } else if days <= 7 {
        format!("{days} 天前")
    } else {
        dt.format("%m/%d").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn popup_color_grid_is_six_by_two() {
        assert_eq!(POPUP_COLORS.len(), 12);
        assert_eq!(POPUP_COLOR_COLS, 6, "12 色必须排成 6 列");
        let rows: Vec<_> = POPUP_COLORS.chunks(POPUP_COLOR_COLS).collect();
        assert_eq!(rows.len(), 2, "12 色必须正好两行");
        assert!(rows.iter().all(|row| row.len() == 6), "两行都要排满 6 格");
    }

    #[::core::prelude::v1::test]
    fn color_cells_divide_available_width_evenly() {
        let cell = color_cell_width(248.0);
        assert!((cell * 6.0 - 248.0).abs() < 0.01, "六格等宽铺满可用宽度");
        assert!(cell >= 24.0, "格子不能小于色块本身");
        assert_eq!(color_cell_width(60.0), 24.0, "极窄窗口仍保证色块放得下");
    }

    #[::core::prelude::v1::test]
    fn reader_more_menu_keeps_one_inspector_entry_point() {
        // 信息面板只能有阅读顶栏一个开关；「更多」菜单不得再出现第二个可勾选项。
        assert_eq!(
            reader_more_entries(false),
            vec![ReaderMoreEntry::CopyMarkdown, ReaderMoreEntry::CopyHtml]
        );
        assert_eq!(
            reader_more_entries(true),
            vec![
                ReaderMoreEntry::Snapshot,
                ReaderMoreEntry::CopyMarkdown,
                ReaderMoreEntry::CopyHtml
            ]
        );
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
        // 3 列 × 200px 卡片、行高 202 + 12 gap、顶部安全区 56。
        let layout = MarqueeLayout {
            mode: ViewMode::Rows,
            cols: 3,
            tile_w: 200.0,
            avail_w: 624.0,
            tile_scale: 240.0,
            top_h: TOP_SAFE_H,
        };
        let row_h = (240.0f32 * 0.84).round() + GRID_GAP;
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
        let hits = marquee_index_hits(&layout, 5, 0.0, TOP_SAFE_H + 10.0, 624.0, TOP_SAFE_H + 100.0);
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
            let row_tile_h = (layout.tile_scale * 0.84).clamp(130.0, 260.0).round();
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
        if self.space != AppSpace::Gallery || self.items.is_empty() {
            return;
        }
        let Some((anchor, base)) = self.marquee_anchor.clone() else {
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
        let scroll_top = (-self.list_handle.offset().y.as_f32()).max(0.0);
        let x0 = sx.min(px_);
        let x1 = sx.max(px_);
        let y0 = sy.min(py) + scroll_top;
        let y1 = sy.max(py) + scroll_top;

        let hits = self.marquee_hit_ids(x0, y0, x1, y1);
        let base_set: std::collections::HashSet<&str> =
            base.iter().map(String::as_str).collect();
        let hit_set: std::collections::HashSet<&str> =
            hits.iter().map(String::as_str).collect();
        // 按条目顺序生成选区，工具条与检查器等既有逻辑拿到的顺序保持稳定。
        let next: Vec<ItemId> = self
            .items
            .iter()
            .filter(|item| {
                base_set.contains(item.id.as_str()) || hit_set.contains(item.id.as_str())
            })
            .map(|item| item.id.clone())
            .collect();
        let changed = next != self.selection;
        self.selection = next;
        self.marquee = Some(MarqueeState {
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
        let was_active = self.marquee.as_ref().map(|m| m.active).unwrap_or(false);
        self.marquee = None;
        self.marquee_anchor = None;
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
        if self.items.is_empty() || x1 <= x0 || y1 <= y0 {
            return Vec::new();
        }
        let top_h = TOP_SAFE_H + self.top_banner_extra();
        let layout = MarqueeLayout {
            mode: self.view_mode,
            cols: self.cols,
            tile_w: self.tile_w,
            avail_w: self.avail_w,
            tile_scale: self.tile_scale,
            top_h,
        };
        let indices = match self.view_mode {
            ViewMode::Waterfall => self
                .mason
                .iter()
                .filter(|card| {
                    rect_intersects(card.x, card.y, self.tile_w, card.h, x0, y0, x1, y1)
                })
                .map(|card| card.ix)
                .collect(),
            _ => marquee_index_hits(&layout, self.items.len(), x0, y0, x1, y1),
        };
        indices
            .into_iter()
            .filter_map(|ix| self.items.get(ix).map(|item| item.id.clone()))
            .collect()
    }
}
