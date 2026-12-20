//! 悬浮轻胶囊工具栏（Resurf 风格）。
//!
//! - 悬浮于纯白画廊顶部，配合柔和渐隐底让滚动图片自然掠过下方，空白处可直接拖窗。
//! - macOS 下随侧栏宽度连续避让红绿灯安全区（84px）。
//! - 中间视图标题点击平滑滚回顶部（不再反直觉跳回全部）。

use crate::fake::fmt_num;
use crate::palette::{alpha_mul, transparent};
use crate::ui::metrics;
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, NavSel, PopupKind};
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 图库工具栏需要为右上角窗口控制区让出的宽度；剪藏中栏/检查器已遮挡时为 0。
/// 只有窗口控制按钮真的位于标题栏右侧（Windows / Linux）才避让；macOS 与网页
/// 演示的圆点在左上角，避让恒为 0。
pub(crate) fn window_controls_avoid(is_gallery: bool, inspector_w: f32, controls_on_right: bool) -> f32 {
    if is_gallery && controls_on_right {
        (crate::WINDOW_CONTROLS_W - inspector_w.max(0.0)).max(0.0)
    } else {
        0.0
    }
}

/// 顶栏可用内容宽度低于该值时，搜索按钮收起文案与键帽，仅保留放大镜图标。
pub(crate) const SEARCH_COMPACT_CONTENT_W: f32 = 700.0;

/// 搜索按钮是否进入紧凑纯图标形态：侧栏收起（左侧多出展开胶囊）或内容区偏窄时。
pub(crate) fn search_button_compact(sidebar_collapsed: bool, content_w: f32) -> bool {
    sidebar_collapsed || content_w < SEARCH_COMPACT_CONTENT_W
}

impl AppView {
    pub(crate) fn pill_inner_btn(
        &self,
        key: &str,
        icon: IconName,
        active: bool,
        enabled: bool,
        dot: bool,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = if enabled { self.hover_value(key) } else { 0.0 };
        pill_icon_btn_shell(key, icon, active, enabled, hover, &p)
            .when(dot, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .right(px(4.))
                        .w(px(5.))
                        .h(px(5.))
                        .rounded(px(3.))
                        .bg(p.accent),
                )
            })
    }

    /// 单按钮胶囊（侧栏收起时的展开钮）：使用 28×28 内部按钮，与 32×32 外框贴合。
    fn pill_single_inner_btn(&self, key: &str, icon: IconName, active: bool, enabled: bool) -> Stateful<Div> {
        pill_single_icon_btn_shell(
            key,
            icon,
            active,
            enabled,
            if enabled { self.hover_value(key) } else { 0.0 },
            &self.palette,
        )
    }

    /// 纯图标按钮 + 悬停提示（标签 + 平台化快捷键）。
    pub(crate) fn pill_inner_btn_tipped(
        &self,
        key: &str,
        icon: IconName,
        active: bool,
        enabled: bool,
        dot: bool,
        label: &str,
        shortcut: Option<&str>,
    ) -> Stateful<Div> {
        let btn = self.pill_inner_btn(key, icon, active, enabled, dot);
        if !enabled {
            return btn;
        }
        let placement = if matches!(key, "tb:back" | "tb:forward") {
            TipPlacement::BelowLeft
        } else {
            TipPlacement::BelowRight
        };
        with_icon_tip(
            btn,
            &self.palette,
            self.active_tip(),
            key,
            placement,
            label,
            shortcut,
        )
    }

    /// 顶栏全局搜索入口（⌘K / Ctrl+K）：图标 + 搜索 + 键帽，一眼能看见。
    fn global_search_btn(&self, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let key = "tb:global-search";
        let hover = self.hover_value(key);
        let combo = crate::ui::shortcuts::command_combo_label("search.panel");
        let active = self.navigation.search_panel.is_some();
        let bg = crate::ui::shared::pill::pill_button_bg(active, true, hover, &p);
        let fg = crate::ui::shared::pill::pill_icon_fg(active, true, hover, &p);
        let mut btn = h_flex()
            .id(key)
            .track_focus(&self.toolbar_search_focus)
            .border_1()
            .border_color(transparent())
            .focus_visible(move |style| style.border_color(p.accent))
            .relative()
            .h(px(metrics::TOOLBAR_PILL_BTN_H))
            .gap(px(metrics::SPACE_6))
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(bg)
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(compact, |d| d.w(px(metrics::TOOLBAR_PILL_BTN_W)).px(px(0.)))
            .when(!compact, |d| d.px(px(metrics::SPACE_8)))
            .child(icon_el(IconName::Search, metrics::ICON_TOOLBAR, fg));
        if !compact {
            btn = btn.child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(crate::i18n::t("搜索")),
            )
            .child(
                div()
                    .h(px(16.))
                    .px(px(4.))
                    .rounded(px(4.))
                    .bg(alpha_mul(p.raised, 0.9))
                    .border_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .text_size(px(9.5))
                    .text_color(p.text_tertiary)
                    .child(combo.clone()),
            );
        }
        #[cfg(feature = "devtools")]
        {
            btn = btn.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.toolbar_search.clone(),
            ));
        }
        let btn = btn.on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("tb:global-search", if *h { 1. } else { 0. });
            if *h {
                this.tip_enter("toolbar", "tb:global-search");
            } else {
                this.tip_leave("toolbar", "tb:global-search");
            }
            cx.notify();
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.tip_press("toolbar", "tb:global-search");
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.open_search_panel(window, cx);
        }));
        with_icon_tip(
            btn,
            &p,
            self.active_tip(),
            key,
            TipPlacement::BelowRight,
            crate::i18n::t("全局搜索"),
            Some(&combo),
        )
    }

    pub fn render_toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let top_bg_solid = alpha_mul(p.canvas, 0.94);
        let top_bg_clear = alpha_mul(p.canvas, 0.0);

        let is_macos = crate::platform::caps().is_macos;
        let left_pad = if is_macos {
            (crate::MAC_TRAFFIC_LIGHT_SAFE_W - self.chrome.sidebar_spring.value.max(0.0)).max(
                if self.space == AppSpace::Clips { 10.0 } else { 16.0 },
            )
        } else if self.space == AppSpace::Clips {
            10.0
        } else {
            16.0
        };
        // 仅图库工具栏贴近窗口右缘；剪藏中栏右侧是阅读栏，窗口控制在最右侧，
        // 不能给中栏标题额外留 124px。检查器展开后已经挡住窗口控制区，也无需再避让。
        let window_controls_avoid = window_controls_avoid(
            self.space == AppSpace::Gallery,
            self.chrome.inspector_spring.value,
            crate::platform::caps().window_controls_on_right,
        );
        let right_pad = if self.space == AppSpace::Clips {
            10.0
        } else {
            16.0
        } + window_controls_avoid;

        let mut bar = h_flex()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(52.))
            .pl(px(left_pad))
            .pr(px(right_pad))
            .gap(px(metrics::SPACE_8))
            .items_center()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(top_bg_solid, 0.0),
                linear_color_stop(top_bg_clear, 1.0),
            ));

        // 侧栏收起时展示展开侧栏轻胶囊（单按钮 32×32，与展开态收起按钮同几何）。
        if self.chrome.sidebar_collapsed {
            let expand_pill = pill_single_group(&p).flex_shrink_0().child(
                self.pill_single_inner_btn("tb:sidebar-open", IconName::PanelLeftOpen, false, true)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("tb:sidebar-open", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.set_sidebar_collapsed(false);
                        cx.notify();
                    })),
            );
            bar = bar.child(expand_pill);
        }

        // 左：后退 / 前进合并轻胶囊（图库模式展示；剪藏三栏中栏紧凑留给标题）
        if self.space == AppSpace::Gallery {
            let back_on = self.can_go_back();
            let fwd_on = self.can_go_forward();
            let hist_pill = pill_group(&p)
                .child(
                    self.pill_inner_btn_tipped("tb:back", IconName::ChevronLeft, false, back_on, false, crate::i18n::t("后退"), Some(&crate::ui::shortcuts::command_combo_label("nav.history_back")))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("tb:back", if *h { 1. } else { 0. });
                            if *h {
                                this.tip_enter("toolbar", "tb:back");
                            } else {
                                this.tip_leave("toolbar", "tb:back");
                            }
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.tip_press("toolbar", "tb:back");
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.hist_back(window, cx);
                        })),
                )
                .child(
                    self.pill_inner_btn_tipped("tb:forward", IconName::ChevronRight, false, fwd_on, false, crate::i18n::t("前进"), Some(&crate::ui::shortcuts::command_combo_label("nav.history_forward")))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("tb:forward", if *h { 1. } else { 0. });
                            if *h {
                                this.tip_enter("toolbar", "tb:forward");
                            } else {
                                this.tip_leave("toolbar", "tb:forward");
                            }
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.tip_press("toolbar", "tb:forward");
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.hist_forward(window, cx);
                        })),
                );
            bar = bar.child(hist_pill);
        }
        if let Some(pill) = self.render_return_to_search_pill(cx) {
            bar = bar.child(pill);
        }

        if self.space == AppSpace::Gallery {
            // 内容区标题居中，后退胶囊保持在标题左侧的独立区域。
            bar = bar.child(
                div()
                    .flex_1()
                    .h_full()
                    .block_mouse_except_scroll()
                    .window_control_area(WindowControlArea::Drag),
            );
        }

        // 当前位置紧邻历史导航，空白拖动区域统一留在标题与右侧工具组之间。
        // Quiet 仓库同样用这一枚标题胶囊：河马图标 + 仓库名 + 张数。
        {
            let key = "tb:viewpill";
            let hover = self.hover_value(key);
            let is_quiet = matches!(self.navigation.nav, NavSel::QuietRepo(_));
            let is_apple = self.is_apple_repo_active();
            let total = if self.apple_display_unverified() {
                "—".to_string()
            } else if is_quiet {
                let count = if self.quiet.folder_filter.active() {
                    Some(self.quiet.flat.len())
                } else {
                    self.quiet.phase.total().or_else(|| {
                        if is_apple {
                            return None;
                        }
                        self.active_quiet_repo()
                            .and_then(|repo| self.quiet.repo_counts.get(&repo.id).copied())
                    })
                };
                count.map(fmt_num).unwrap_or_else(|| "—".to_string())
            } else if self.space == AppSpace::Gallery
                && self.external_search.active
                && self.external_search.generation == self.query_gen
                && self.external_search.total_is_lower_bound()
            {
                // 索引过滤后总数无法确认：明确显示下界截断，绝不冒充精确总数。
                format!("{}+", fmt_num(self.external_search.items.len()))
            } else {
                fmt_num(self.presentation.roll_total.value())
            };
            let (title_icon, title_icon_color) = match &self.navigation.nav {
                NavSel::Unread => (IconName::CircleDot, p.accent),
                NavSel::Inbox => (IconName::Inbox, p.text_secondary),
                NavSel::All => (
                    if self.space == AppSpace::Clips {
                        IconName::BookOpen
                    } else {
                        IconName::Images
                    },
                    p.text_secondary,
                ),
                NavSel::Archived => (IconName::Archive, p.text_secondary),
                NavSel::Highlighted => (IconName::Highlighter, p.accent),
                NavSel::Uncategorized => (IconName::Folder, p.text_secondary),
                NavSel::Untagged => (IconName::Tag, p.text_secondary),
                NavSel::Tag(_) => (IconName::Hash, p.accent),
                NavSel::Folder(id) => (IconName::Folder, crate::folder_tint_for(&self.collection.folders, id)),
                NavSel::Trash => (IconName::Trash, p.text_secondary),
                NavSel::QuietRepo(_) => (
                    IconName::Folder,
                    self.active_quiet_repo()
                        .map(|repo| {
                            crate::ui::quiet_gallery_view::external_repo_color(
                                repo.kind,
                                repo.color.as_deref(),
                                &repo.id,
                            )
                        })
                        .unwrap_or(p.text_secondary),
                ),
            };
            let icon_el: AnyElement = match self.active_quiet_repo().filter(|_| is_quiet) {
                Some(repo) => crate::ui::quiet_gallery_view::external_repo_icon(
                    repo.kind,
                    metrics::ICON_TOOLBAR,
                    title_icon_color,
                    1.0,
                    p.is_dark,
                ),
                None => {
                    crate::ui::widgets::icon_el(title_icon, metrics::ICON_TOOLBAR, title_icon_color)
                        .into_any_element()
                }
            };
            let total_label = if is_quiet {
                format!("· {total}")
            } else if matches!(self.navigation.nav, NavSel::Inbox | NavSel::Archived) {
                format!("· {total}")
            } else {
                total
            };
            let title_px = metrics::SPACE_6;
            bar = bar.child(
                div()
                    .id(key)
                    .h(px(metrics::CONTROL_TALL))
                    .px(px(title_px))
                    .min_w(px(0.))
                    .max_w(px(if self.space == AppSpace::Clips { 180. } else { 320. }))
                    .overflow_hidden()
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, hover))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .child(div().flex_shrink_0().child(icon_el))
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_shrink(1.0)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(metrics::TEXT_TITLE_M))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(relative(metrics::LH_TITLE))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(self.nav_name()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .child(total_label),
                    )
                    .when(is_quiet, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.))
                                .h(px(18.))
                                .rounded(px(crate::palette::RADIUS_PILL))
                                .bg(p.subtle)
                                .border_1()
                                .border_color(p.divider)
                                .flex()
                                .items_center()
                                .text_size(px(10.5))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("只读")),
                        )
                    })
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("tb:viewpill", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        // 直接归零：`scroll_to_item(0, Top)` 在首帧 0×0 视口下会被
                        // 算成 Nearest 并残留 -800 偏移，网页 iframe 首屏尤其明显。
                        let top = crate::masonry::top_offset();
                        if this.quiet_gallery_active() {
                            this.quiet.scroll.set_offset(top);
                        } else {
                            this.collection.list_handle.set_offset(top);
                        }
                        cx.notify();
                    }))
                    // 同排胶囊一并挡住下层：点标题只滚回顶部，不清选中。
                    .occlude(),
            );
        }
        bar = bar.children(self.render_toolbar_filter_chips(&p, cx));

        bar = bar.child(
            div()
                .flex_1()
                .h_full()
                // 中间空白：拖拽与滚轮照旧，但点击不穿透到画廊清选中。
                .block_mouse_except_scroll()
                .window_control_area(WindowControlArea::Drag),
        );

        // 右侧按钮组：
        // - 剪藏模式为紧凑的搜索与筛选胶囊；
        // - 图库模式保持两组轻胶囊（筛选+搜索 / 导入+检查器开关）。
        let filter_active = self.navigation.popup == Some(PopupKind::Filter);
        let quiet_folder_view = self.quiet_gallery_active()
            && self
                .active_quiet_repo()
                .is_some_and(|repo| repo.kind == fullfold_core::config::settings::ExternalRepoKind::Folder)
            && matches!(
                self.quiet.phase,
                crate::ui::quiet_gallery_view::QuietGalleryPhase::Ready(_)
                    | crate::ui::quiet_gallery_view::QuietGalleryPhase::Loading
            );
        let quiet_eagle_view = self.quiet_gallery_active()
            && self
                .active_quiet_repo()
                .is_some_and(|repo| repo.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle)
            && matches!(
                self.quiet.phase,
                crate::ui::quiet_gallery_view::QuietGalleryPhase::Ready(_)
                    | crate::ui::quiet_gallery_view::QuietGalleryPhase::Loading
            );
        let quiet_eagle_folder = self.quiet_gallery_active()
            && self
                .active_quiet_repo()
                .is_some_and(|repo| repo.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle)
            && self.quiet.folder_filter.eagle_folder.is_some();
        let has_filters = if quiet_folder_view {
            !self.quiet.folder_filter.selected_tags.is_empty()
        } else if quiet_eagle_folder {
            true
        } else {
            !self.navigation.conds.is_empty()
        };
        let filter_btn = self
            .pill_inner_btn_tipped(
                "tb:filter",
                IconName::ListFilter,
                filter_active,
                true,
                has_filters,
                crate::i18n::t("筛选"),
                None,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("tb:filter", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("toolbar", "tb:filter");
                } else {
                    this.tip_leave("toolbar", "tb:filter");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("toolbar", "tb:filter");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.navigation.popup == Some(PopupKind::Filter) {
                    this.close_popup();
                } else {
                    this.open_popup(PopupKind::Filter, false);
                }
                cx.notify();
            }));
        if self.space == AppSpace::Gallery {
            // 检查器一键开关：展开时高亮，点击直接切换，不再弹二级菜单。
            // 图标用 PanelRight，与左侧侧栏 PanelLeft 左右对称。
            // 剪藏空间不再放这里：开关位于阅读栏顶栏右侧（方案 A）。
            let inspector_btn = self
                .pill_inner_btn_tipped(
                    "tb:inspector",
                    IconName::PanelRight,
                    !self.chrome.inspector_state.collapsed(),
                    true,
                    false,
                    crate::i18n::t("信息栏"),
                    Some(&crate::ui::shortcuts::command_combo_label("panel.inspector")),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("tb:inspector", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("toolbar", "tb:inspector");
                    } else {
                        this.tip_leave("toolbar", "tb:inspector");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("toolbar", "tb:inspector");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_inspector();
                    cx.notify();
                }));
            if self.quiet_gallery_active() {
                // 外部只读源：Folder 复用筛选入口做跨文件夹标签筛选，Eagle 复用同一入口浏览可见文件夹；
                // 其它外部源只保留刷新 + 信息栏开关，绝不改主图库筛选。
                let refresh = with_icon_tip(
                    crate::ui::quiet_gallery_view::quiet_refresh_button(self, cx),
                    &p,
                    self.active_tip(),
                    "qg:refresh",
                    TipPlacement::BelowRight,
                    crate::i18n::t("刷新外部仓库"),
                    None,
                );
                let group = if quiet_folder_view || quiet_eagle_view {
                    pill_group(&p)
                        .flex_shrink_0()
                        .child(filter_btn)
                        .child(refresh)
                        .child(inspector_btn)
                } else {
                    pill_group(&p)
                        .flex_shrink_0()
                        .child(refresh)
                        .child(inspector_btn)
                };
                bar = bar.child(group);
            } else {
                let compact_search = search_button_compact(
                    self.chrome.sidebar_collapsed,
                    self.collection.content_w,
                );
                let group1 = pill_group(&p)
                    .flex_shrink_0()
                    .child(self.global_search_btn(compact_search, cx))
                    .child(filter_btn);
                let group2 = if self.navigation.nav == NavSel::Trash {
                    // 回收站顶栏：导入「+」位置改为「清空」；整仓为空时不显示清空入口。
                    let mut group = pill_group(&p).flex_shrink_0();
                    if self.trash_total() > 0 {
                        let key = "tb:empty-trash";
                        let hover = self.hover_value(key);
                        group = group.child(
                            div()
                                .id(key)
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(7.))
                                .bg(alpha_mul(p.hover, hover))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(crate::palette::mix(p.text_secondary, p.text, hover))
                                .child(crate::i18n::t("清空"))
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("tb:empty-trash", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.open_confirm_empty_trash_dialog(cx);
                                })),
                        );
                    }
                    group
                } else {
                    pill_group(&p).flex_shrink_0().child(
                        self.pill_inner_btn_tipped(
                            "tb:import",
                            IconName::Plus,
                            self.navigation.popup == Some(PopupKind::ImportMenu) && !self.navigation.popup_anchor_left,
                            self.lib.is_some() && self.interaction.import.is_none(),
                            false,
                            crate::i18n::t("导入"),
                            Some(&crate::ui::shortcuts::command_combo_label("item.paste")),
                        )
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("tb:import", if *h { 1. } else { 0. });
                            if *h {
                                this.tip_enter("toolbar", "tb:import");
                            } else {
                                this.tip_leave("toolbar", "tb:import");
                            }
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.tip_press("toolbar", "tb:import");
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.lib.is_some() && this.interaction.import.is_none() {
                                if this.navigation.popup == Some(PopupKind::ImportMenu) && !this.navigation.popup_anchor_left {
                                    this.close_popup();
                                } else {
                                    this.open_popup(PopupKind::ImportMenu, false);
                                }
                            }
                            cx.notify();
                        })),
                    )
                };
                // 信息栏开关收在「导入」之后，既有按钮顺序与位置语义不变。
                let group2 = group2.child(inspector_btn);
                bar = bar.child(group1).child(group2);
            }
        } else {
            let compact_search = search_button_compact(
                self.chrome.sidebar_collapsed,
                self.collection.content_w,
            );
            let merged = pill_group(&p)
                .flex_shrink_0()
                .child(self.global_search_btn(compact_search, cx))
                .child(filter_btn);
            bar = bar.child(merged);
        }

        // 侧栏收起（或剪藏聚焦隐藏侧栏）时，20px 更新圆徽无缝挪到顶栏右侧，保证绝不漏看。
        // 剪藏三栏且阅读区已打开时，由阅读区顶栏最右端承载（更贴近窗口右上角），此处不重复挂载。
        let sidebar_hidden = self.chrome.sidebar_collapsed
            || (self.space == AppSpace::Clips && self.clip_focus_mode);
        let reader_header_owns_badge = self.space == AppSpace::Clips && self.clip_reader.is_some();
        if sidebar_hidden && !reader_header_owns_badge {
            if let Some(badge) =
                self.render_update_badge("update:badge:top", TipPlacement::BelowRight, cx)
            {
                bar = bar.child(badge);
            }
        }

        bar
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn clips_toolbar_never_reserves_window_controls() {
        assert_eq!(super::window_controls_avoid(false, 0.0, true), 0.0);
    }

    #[::core::prelude::v1::test]
    fn gallery_reserves_controls_only_until_inspector_covers_them() {
        assert_eq!(super::window_controls_avoid(true, 0.0, true), 124.0);
        assert_eq!(super::window_controls_avoid(true, 100.0, true), 24.0);
        assert_eq!(super::window_controls_avoid(true, 308.0, true), 0.0);
        // macOS 与网页演示的窗口控制在左上角：右侧不避让。
        assert_eq!(super::window_controls_avoid(true, 0.0, false), 0.0);
    }

    #[::core::prelude::v1::test]
    fn search_button_compacts_when_collapsed_or_narrow() {
        use super::search_button_compact;
        // 侧栏收起（即使内容区变宽）也要收起键帽，给标题与计数让位。
        assert!(search_button_compact(true, 1200.0));
        // 窄内容区（剪藏窄栏 / 小窗）自动紧凑，只留放大镜。
        assert!(search_button_compact(false, 520.0));
        assert!(search_button_compact(false, 699.0));
        // 常规宽图库窗口保留「搜索 + ⌘K/Ctrl+K」完整入口。
        assert!(!search_button_compact(false, 812.0));
    }

    #[::core::prelude::v1::test]
    fn wasm_caps_never_reserve_topbar_controls() {
        let wasm = crate::platform::caps::PlatformCaps::for_target(false, false, true);
        assert_eq!(
            super::window_controls_avoid(true, 0.0, wasm.window_controls_on_right),
            0.0
        );
        let windows = crate::platform::caps::PlatformCaps::for_target(false, true, false);
        assert_eq!(
            super::window_controls_avoid(true, 0.0, windows.window_controls_on_right),
            124.0
        );
    }
}
