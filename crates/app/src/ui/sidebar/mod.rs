//! 全出血轻雾面侧栏（Resurf 风格）。
//!
//! - 支持将单选/多选素材卡片直接拖到侧栏文件夹（归入）、标签（打标）、回收站（删除）。
//! - 支持将 Finder/外部文件直接拖到指定侧栏文件夹导入归类。
//! - 支持文件夹树折叠展开、右键菜单（新建子文件夹/重命名/删除）、双击重命名、拖拽调整父子层级。

use crate::api::Folder;
use crate::bg::Job;
use crate::fake::fmt_num;
use crate::palette::{alpha_mul, folder_tint, mix, transparent};
use crate::ui::metrics;
use crate::ui::widgets::*;
use crate::{
    AppSpace, AppView, ContextMenu, ContextMenuKind, DragFolder, DragGhost, DragItems, NavSel,
    PopupKind,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

const CLIPS_SYSTEM_NAVS: [(&str, IconName, NavSel); 3] = [
    ("收件箱", IconName::Inbox, NavSel::Inbox),
    ("全部", IconName::BookOpen, NavSel::All),
    ("归档", IconName::Archive, NavSel::Archived),
];

/// 侧栏行统一左内边距、图标槽与图标/文字间距；三组行共用同一套轴线。
const SIDEBAR_ROW_PAD: f32 = 10.0;
const SIDEBAR_ICON_SLOT: f32 = 16.0;
const SIDEBAR_ROW_GAP: f32 = 8.0;

/// 空回收站不弹出没有条目的右键空壳。
fn should_open_trash_nav_menu(trash_total: usize) -> bool { trash_total > 0 }

/// 底部极简栏几何：左右内边距、右侧「主题 / 设置」按钮尺寸与间距。
const BOTTOM_BAR_PAD_X: f32 = 10.0;
const BOTTOM_BAR_ACTION_SIZE: f32 = 28.0;
const BOTTOM_BAR_ACTION_GAP: f32 = 2.0;
const BOTTOM_BAR_GAP: f32 = 4.0;

/// 底部极简栏左侧「库切换」按钮可用的最大宽度：
/// 侧栏宽 − 左右内边距 − 右侧按钮（主题 / 设置，以及可见时的更新圆徽）及其间距 − 栏内 gap，
/// 窄侧栏下限为 0。`extra_actions` 为圆徽等额外动作数（0 或 1）。
fn bottom_bar_library_width(sidebar_width: f32, extra_actions: usize) -> f32 {
    let count = 2 + extra_actions;
    let actions = BOTTOM_BAR_ACTION_SIZE * count as f32 + BOTTOM_BAR_ACTION_GAP * (count - 1) as f32;
    (sidebar_width - BOTTOM_BAR_PAD_X * 2.0 - BOTTOM_BAR_GAP - actions).max(0.0)
}

const GALLERY_SYSTEM_NAVS: [(&str, IconName, NavSel); 3] = [
    ("收件箱", IconName::Inbox, NavSel::Inbox),
    ("全部", IconName::Images, NavSel::All),
    ("归档", IconName::Archive, NavSel::Archived),
];

/// 侧栏专用分组标题：浅色玻璃底上加深一档，保证「文件夹 / 标签」清晰可读。
fn sidebar_section_label(text: &str, p: &crate::palette::Palette) -> Div {
    t_caption()
        .font_weight(FontWeight::MEDIUM)
        .text_color(crate::palette::sidebar_section_text(p))
        .child(text.to_string())
}

/// 网页演示版：macOS 桌面窗口左上角的红黄绿交通灯。
/// 仅装饰、无关闭/最小化行为；实色 + 细描边对齐 macOS 原生观感。
#[cfg(target_family = "wasm")]
fn web_traffic_lights() -> Div {
    let dot = |fill: u32, edge: Hsla| {
        div()
            .w(px(13.))
            .h(px(13.))
            .rounded(px(6.5))
            .bg(rgb(fill))
            .border_1()
            .border_color(edge)
    };
    h_flex()
        // header 已有 px(12.)，再补 4px 让红灯左缘落在 x=16；
        // 13px 圆点在 52px header 内垂直居中（y≈19.5）。
        .pl(px(4.))
        .flex_shrink_0()
        .items_center()
        .gap(px(8.))
        .child(dot(0xFF5F57, crate::palette::with_alpha(0xE0443E, 0.85)))
        .child(dot(0xFEBC2E, crate::palette::with_alpha(0xDEA123, 0.85)))
        .child(dot(0x28C840, crate::palette::with_alpha(0x1AAB29, 0.85)))
}

impl AppView {
    fn row_shell(
        &self,
        key: &str,
        indent: f32,
        selected: bool,
        hover: f32,
        fullscreen: bool,
    ) -> Stateful<Div> {
        let p = self.palette;
        let bg = if selected {
            crate::palette::sidebar_active(&p, fullscreen)
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        div()
            .id(key.to_string())
            .relative()
            .h(px(31.))
            .flex_shrink_0()
            .pl(px(SIDEBAR_ROW_PAD + indent))
            .pr(px(SIDEBAR_ROW_PAD))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(bg)
            .when(selected, |d| d.shadow(crate::ui::widgets::seg_thumb_shadow(p.is_dark)))
            .flex()
            .items_center()
            .gap(px(SIDEBAR_ROW_GAP))
            .cursor_pointer()
    }

    fn capsule_icon_btn(&self, key: &str, icon: IconName, active: bool) -> Stateful<Div> {
        pill_icon_btn_shell(key, icon, active, true, self.hover_value(key), &self.palette)
    }

    pub fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let width = self.chrome.sidebar_spring.value.clamp(0.0, 400.0);
        let fullscreen = window.is_fullscreen();

        #[cfg(target_family = "wasm")]
        let outer_bg = crate::palette::web_glass_panel(&p);
        #[cfg(not(target_family = "wasm"))]
        let outer_bg = crate::palette::glass_panel(&p, fullscreen);
        let mut outer = v_flex()
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .bg(outer_bg)
            .when(!(crate::native_glass::supported() && !fullscreen), |d| {
                d.border_t_1()
                    .border_color(crate::palette::glass_highlight(&p))
            })
            .when(width > 1.0, |d| d.border_r_1().border_color(p.divider))
            .overflow_hidden();

        if width < 1.0 {
            return outer;
        }

        let mut inner = v_flex().w(px(self.chrome.sidebar_w)).h_full().flex_shrink_0();

        let nav = self.navigation.nav.clone();
        let row_text_default = crate::palette::sidebar_row_text(&p);

        // —— 顶部标题栏区 ——
        {
            #[cfg(not(target_family = "wasm"))]
            let lib_name = self
                .lib
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_else(|| crate::edition::current().app_name().to_string());

            #[allow(unused_mut)]
            let mut import_btn = self.capsule_icon_btn(
                "side:import",
                IconName::Plus,
                self.navigation.popup == Some(PopupKind::ImportMenu) && self.navigation.popup_anchor_left,
            );
            #[cfg(feature = "devtools")]
            {
                import_btn = import_btn.relative().child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.sidebar_add_btn.clone(),
                ));
            }
            let import_btn = import_btn
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("side:import", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("sidebar", "side:import");
                    } else {
                        this.tip_leave("sidebar", "side:import");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("sidebar", "side:import");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.navigation.popup == Some(PopupKind::ImportMenu) && this.navigation.popup_anchor_left {
                        this.close_popup();
                    } else {
                        this.open_popup(PopupKind::ImportMenu, true);
                    }
                    cx.notify();
                }));
            let import_btn = with_icon_tip(
                import_btn,
                &p,
                self.active_tip(),
                "side:import",
                TipPlacement::BelowLeft,
                crate::i18n::t("导入素材"),
                None,
            );
            let collapse_shortcut = crate::ui::shortcuts::command_combo_label("panel.sidebar");
            let collapse_btn = self.capsule_icon_btn("side:collapse", IconName::PanelLeft, false)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("side:collapse", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("sidebar", "side:collapse");
                    } else {
                        this.tip_leave("sidebar", "side:collapse");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("sidebar", "side:collapse");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.set_sidebar_collapsed(true);
                    cx.notify();
                }));
            let collapse_btn = with_icon_tip(
                collapse_btn,
                &p,
                self.active_tip(),
                "side:collapse",
                TipPlacement::BelowLeft,
                crate::i18n::t("收起侧栏"),
                Some(&collapse_shortcut),
            );

            let header_pill = pill_group_with_bg(&p, crate::palette::sidebar_pill(&p, fullscreen))
                .flex_shrink_0()
                .child(import_btn)
                .child(collapse_btn);

            let mut header = h_flex()
                .h(px(52.))
                .px(px(12.))
                .gap(px(8.))
                .flex_shrink_0()
                .items_center()
                .justify_between();

            // 网页演示版统一 macOS 外观：左上角装饰性交通灯，右上角不放任何
            // Windows 最小化/最大化/关闭按钮；桌面端分支保持原样。
            #[cfg(target_family = "wasm")]
            {
                header = header.child(web_traffic_lights());
            }

            #[cfg(not(target_family = "wasm"))]
            {
                if crate::platform::caps().is_macos {
                    header = header.child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w(px(72.))
                            .window_control_area(WindowControlArea::Drag),
                    );
                } else {
                    #[allow(unused_mut)]
                    let mut title = div()
                        .relative()
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .pl(px(4.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .text_ellipsis()
                        .window_control_area(WindowControlArea::Drag);
                    #[cfg(feature = "devtools")]
                    {
                        title = title.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.sidebar_title.clone(),
                        ));
                    }
                    header = header.child(title.child(lib_name));
                }
            }

            inner = inner.child(header.child(header_pill));
        }

        // —— 空间切换：网页剪藏（三栏 Cubox） vs 图库（瀑布流素材库） ——
        {
            let is_clips = self.space == AppSpace::Clips;
            // 共享滑块底座：0 = 剪藏，1 = 图像。百分比定位让窄窗/宽窗都精确落在
            // 两个等宽分段上；retarget 从当前动画位置接力，快速连点不闪跳。
            let slide = self.presentation.space_slide.value(Instant::now()).clamp(0., 1.);
            let muted = crate::palette::sidebar_muted_text(&p);
            let thumb = seg_slide_thumb(&p, slide, 2, 2.0, crate::palette::RADIUS_TROUGH);
            let seg = h_flex()
                .mx(px(10.))
                .mb(px(8.))
                .p(px(2.))
                .h(px(30.))
                .rounded(px(crate::palette::RADIUS_TROUGH))
                .bg(crate::palette::seg_trough(&p))
                .border_1()
                .border_color(crate::palette::seg_trough_border(&p))
                .shadow(seg_trough_shadow(p.is_dark))
                .gap(px(2.))
                .flex_shrink_0()
                .child(
                    h_flex()
                        .relative()
                        .id("side:space:clips")
                        .flex_1()
                        .h_full()
                        .gap(px(6.))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(thumb)
                        .child(icon_el(
                            IconName::BookOpen,
                            metrics::ICON_ROW,
                            mix(p.text, muted, slide),
                        ))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_BODY))
                                .font_weight(if is_clips {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(mix(p.text, muted, slide))
                                .child(crate::i18n::t("剪藏")),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.set_space(AppSpace::Clips, window, cx);
                        })),
                )
                .child(
                    h_flex()
                        .id("side:space:gallery")
                        .flex_1()
                        .h_full()
                        .gap(px(6.))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icon_el(
                            IconName::Images,
                            metrics::ICON_ROW,
                            mix(muted, p.text, slide),
                        ))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_BODY))
                                .font_weight(if !is_clips {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(mix(muted, p.text, slide))
                                .child(crate::i18n::t("图像")),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.set_space(AppSpace::Gallery, window, cx);
                        })),
                );
            inner = inner.child(seg);
        }

        // —— 统一可滚动导航列表 ——
        let scroll = self.render_sidebar_navigation(fullscreen, window, cx);
        inner = inner.child(scroll);

        // —— 回收站：固定在文件夹 / 标签列表下方、贴近底栏，与顶部主导航区分 ——
        {
            let key = "nav:回收站";
            let selected = nav == NavSel::Trash;
            let hover = self.hover_value(key);
            let fg = if selected { p.text } else { row_text_default };
            let danger = p.danger;
            let danger_soft = alpha_mul(danger, 0.14);
            let row = self
                .row_shell(key, 0., selected, hover, fullscreen)
                .child(icon_el(
                    IconName::Trash,
                    SIDEBAR_ICON_SLOT,
                    if selected { p.text } else { p.text_secondary },
                ))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                        .text_color(fg)
                        .child(crate::i18n::t("回收站")),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(crate::palette::sidebar_section_text(&p))
                        .child(fmt_num(self.collection.counts.trashed)),
                )
                .drag_over::<DragItems>(move |s, _, _, _| s.bg(danger_soft).border_color(danger))
                .on_drop(cx.listener(|this, drag: &DragItems, _, cx| {
                    this.request_trash(drag.ids.clone(), cx);
                }))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("nav:回收站", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if !should_open_trash_nav_menu(this.trash_total()) {
                            return;
                        }
                        this.show_context_menu(ContextMenu {
                            kind: ContextMenuKind::TrashNav,
                            pos: ev.position,
                        });
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.set_nav(NavSel::Trash, window, cx);
                }));

            inner = inner.child(
                v_flex()
                    .flex_shrink_0()
                    .px(px(10.))
                    .pt(px(6.))
                    .pb(px(4.))
                    .border_t_1()
                    .border_color(alpha_mul(p.divider, 0.7))
                    .child(row),
            );
        }

        // —— 侧栏底部更新卡片（Quiet 式，一次性、不遮挡正文） ——
        if self.updates.whats_new_open {
            inner = inner.child(self.render_whats_new_card(window, cx));
        }

        // —— 底部极简栏：库切换 + 更新圆徽 + 主题切钮 + 设置入口 ——
        {
            // 20px 更新圆徽紧邻外观与设置齿轮；静默状态返回 None，不占任何位置。
            let update_badge =
                self.render_update_badge("update:badge", TipPlacement::AboveRight, cx);
            let extra_actions = usize::from(update_badge.is_some());
            let key = "nav:library";
            let hover = self.hover_value(key);
            let name = self
                .lib
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_else(|| crate::i18n::t("打开资料库").to_string());
            let theme_key = "nav:theme";
            let theme_hover = self.hover_value(theme_key);
            let theme_icon = if p.is_dark {
                IconName::Sun
            } else {
                IconName::Moon
            };
            let settings_key = "nav:settings";
            let settings_hover = self.hover_value(settings_key);

            inner = inner.child(
                h_flex()
                    .h(px(44.))
                    .flex_shrink_0()
                    .px(px(BOTTOM_BAR_PAD_X))
                    .items_center()
                    .justify_between()
                    .gap(px(BOTTOM_BAR_GAP))
                    .child(
                        // 左侧占满剩余宽度：短库名保持紧凑胶囊，长库名精确收缩，
                        // 右侧主题/设置按钮永远贴齐右缘并保住 10px 留白。
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .max_w(px(bottom_bar_library_width(self.chrome.sidebar_w, extra_actions)))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id(key)
                                    .relative()
                                    .h(px(30.))
                                    .max_w_full()
                                    .min_w(px(0.))
                                    .px(px(8.))
                                    .rounded(px(8.))
                                    .bg(alpha_mul(p.hover, hover))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .cursor_pointer()
                                    .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "nav:library".into()))
                                    .child(
                                        div().flex_shrink_0().child(icon_el(
                                            IconName::Folders,
                                            metrics::ICON_TOOLBAR,
                                            p.text_secondary,
                                        )),
                                    )
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .flex_shrink(1.)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(metrics::TEXT_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text_secondary)
                                            .child(name),
                                    )
                                    .child(
                                        div().flex_shrink_0().child(icon_el(
                                            IconName::ChevronDown,
                                            12.,
                                            p.text_tertiary,
                                        )),
                                    )
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "nav:library",
                                            if *h { 1. } else { 0. },
                                        );
                                        if *h {
                                            this.tip_enter("sidebar", "nav:library");
                                        } else {
                                            this.tip_leave("sidebar", "nav:library");
                                        }
                                        cx.notify();
                                    }))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.tip_press("sidebar", "nav:library");
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_welcome(true);
                                        cx.notify();
                                    }))
                                    .map(|btn| {
                                        with_icon_tip(
                                            btn,
                                            &p,
                                            self.active_tip(),
                                            key,
                                            TipPlacement::AboveLeft,
                                            crate::i18n::t("切换或新建资料库"),
                                            None,
                                        )
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(BOTTOM_BAR_ACTION_GAP))
                            .items_center()
                            .flex_shrink_0()
                            .when_some(update_badge, |d, badge| d.child(badge))
                            .child(
                                div()
                                    .id(theme_key)
                                    .relative()
                                    .w(px(BOTTOM_BAR_ACTION_SIZE))
                                    .h(px(BOTTOM_BAR_ACTION_SIZE))
                                    .rounded(px(8.))
                                    .bg(alpha_mul(p.hover, theme_hover))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .child(icon_el(
                                        theme_icon,
                                        metrics::ICON_TOOLBAR,
                                        p.text_secondary,
                                    ))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("nav:theme", if *h { 1. } else { 0. });
                                        if *h {
                                            this.tip_enter("sidebar", "nav:theme");
                                        } else {
                                            this.tip_leave("sidebar", "nav:theme");
                                        }
                                        cx.notify();
                                    }))
                                    // macOS 把「激活非前台窗口」的首次点击标记为聚焦点击
                                    // （first_mouse），按 down 立即处理，避免等待 click 配对时
                                    // 因窗口激活触发的重绘而丢掉这一次切换。
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.tip_press("sidebar", "nav:theme");
                                            this.cycle_theme(cx);
                                            cx.notify();
                                        }),
                                    )
                                    .map(|btn| {
                                        with_icon_tip(
                                            btn,
                                            &p,
                                            self.active_tip(),
                                            theme_key,
                                            TipPlacement::AboveRight,
                                            crate::i18n::t("切换主题"),
                                            None,
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id(settings_key)
                                    .relative()
                                    .w(px(BOTTOM_BAR_ACTION_SIZE))
                                    .h(px(BOTTOM_BAR_ACTION_SIZE))
                                    .rounded(px(8.))
                                    .bg(alpha_mul(p.hover, settings_hover))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .child(icon_el(
                                        IconName::Settings,
                                        metrics::ICON_TOOLBAR,
                                        p.text_secondary,
                                    ))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "nav:settings",
                                            if *h { 1. } else { 0. },
                                        );
                                        if *h {
                                            this.tip_enter("sidebar", "nav:settings");
                                        } else {
                                            this.tip_leave("sidebar", "nav:settings");
                                        }
                                        cx.notify();
                                    }))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.tip_press("sidebar", "nav:settings");
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_settings(
                                            crate::ui::settings_modal::SettingsTab::General,
                                            cx,
                                        );
                                    }))
                                    .map(|btn| {
                                        with_icon_tip(
                                            btn,
                                            &p,
                                            self.active_tip(),
                                            settings_key,
                                            TipPlacement::AboveRight,
                                            crate::i18n::t("设置"),
                                            Some(&crate::ui::shortcuts::command_combo_label("settings.open")),
                                        )
                                    }),
                            ),
                    ),
            );
        }

        // 玻璃叠层：顶部反光 + 右缘内高光；透明底由补丁后的画布直接合成。
        #[cfg(target_family = "wasm")]
        {
            outer = outer
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(240.))
                        .bg(crate::palette::web_glass_sheen(&p)),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .right(px(1.))
                        .w(px(1.))
                        .h(px(260.))
                        .bg(crate::palette::web_glass_rim(&p)),
                );
        }

        outer.child(inner)
    }


}

#[cfg(test)]
mod tests {
    use super::{bottom_bar_library_width, should_open_trash_nav_menu, SIDEBAR_ICON_SLOT, SIDEBAR_ROW_GAP, SIDEBAR_ROW_PAD};

    #[::core::prelude::v1::test]
    fn empty_trash_never_opens_a_context_shell() {
        assert!(!should_open_trash_nav_menu(0));
        assert!(should_open_trash_nav_menu(2));
    }

    fn text_left(indent: f32) -> f32 {
        SIDEBAR_ROW_PAD + indent + SIDEBAR_ICON_SLOT + SIDEBAR_ROW_GAP
    }

    #[::core::prelude::v1::test]
    fn top_level_rows_share_one_text_axis() {
        // 系统导航 / 顶级文件夹 / 标签：图标槽 16 + 间距 8 + 左内边距 10 = 34。
        assert_eq!(text_left(0.0), 34.0);
        assert_eq!(SIDEBAR_ICON_SLOT, 16.0);
        assert_eq!(SIDEBAR_ROW_GAP, 8.0);
    }

    #[::core::prelude::v1::test]
    fn nested_folders_indent_by_fourteen() {
        assert_eq!(text_left(14.0), 48.0);
        assert_eq!(text_left(28.0), 62.0);
        assert!(text_left(14.0) > text_left(0.0));
    }

    #[::core::prelude::v1::test]
    fn bottom_bar_library_width_keeps_actions_inside_sidebar() {
        // 220px 侧栏：内边距 20 + 栏内间距 4 + 右侧两枚 28px 按钮与 2px 间距。
        assert_eq!(bottom_bar_library_width(220.0, 0), 138.0);
        // 更新圆徽可见时多占一枚 28px 热区 + 2px 间距：220 侧栏仍留 108px 给库按钮。
        assert_eq!(bottom_bar_library_width(220.0, 1), 108.0);
        // 最窄 180px 侧栏仍有 98px 给库按钮，右侧按钮不会被挤出。
        assert_eq!(bottom_bar_library_width(180.0, 0), 98.0);
        assert_eq!(bottom_bar_library_width(180.0, 1), 68.0);
        // 极窄时下限为 0，不产生负宽度。
        assert_eq!(bottom_bar_library_width(40.0, 0), 0.0);
        assert_eq!(bottom_bar_library_width(40.0, 1), 0.0);
    }

    #[::core::prelude::v1::test]
    fn local_switcher_anchors_to_button_and_falls_back_when_collapsed() {
        use crate::overlay_pos::Rect;
        use crate::ui::onboarding::local_switcher_placement;
        let (l, b, mh) = local_switcher_placement(Some(Rect::new(20.0, 740.0, 140.0, 30.0)), 372.0, 500.0, 1280.0, 800.0);
        assert_eq!((l, b, mh), (20.0, 68.0, 500.0));
        // 靠右越界自动回拉进视口。
        let (l_clamp, _, _) = local_switcher_placement(Some(Rect::new(1000.0, 740.0, 140.0, 30.0)), 372.0, 500.0, 1280.0, 800.0);
        assert_eq!(l_clamp, 900.0);
        // 侧栏折叠或无可见锚点：回退左下安全区。
        assert_eq!(local_switcher_placement(None, 372.0, 500.0, 1280.0, 800.0), (12.0, 16.0, 500.0));
    }
}

mod apple_sidebar;
pub(crate) mod folder_edit;
mod navigation;
mod navigation_focus;
mod updates;
