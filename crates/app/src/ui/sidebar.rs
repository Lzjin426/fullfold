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
use crate::update;
use crate::{
    AppSpace, AppView, ContextMenu, ContextMenuKind, DragFolder, DragGhost, DragItems, NavSel,
    PopupKind,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Instant;

const CLIPS_SYSTEM_NAVS: [(&str, IconName, NavSel); 3] = [
    ("收件箱", IconName::Inbox, NavSel::Inbox),
    ("全部", IconName::BookOpen, NavSel::All),
    ("归档", IconName::Archive, NavSel::Archived),
];

/// 侧栏行统一左内边距、图标槽与图标/文字间距；三组行共用同一套轴线。
const SIDEBAR_ROW_PAD: f32 = 10.0;
const SIDEBAR_ICON_SLOT: f32 = 16.0;
const SIDEBAR_ROW_GAP: f32 = 8.0;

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
            .flex()
            .items_center()
            .gap(px(SIDEBAR_ROW_GAP))
            .cursor_pointer()
    }

    fn capsule_icon_btn(&self, key: &str, icon: IconName, active: bool) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let bg = if active {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        let fg = if active { p.accent } else { p.text_secondary };
        div()
            .id(key.to_string())
            .w(px(26.))
            .h(px(24.))
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(icon, metrics::ICON_ROW, fg))
    }

    pub fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let width = self.sidebar_spring.value.clamp(0.0, 400.0);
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

        let mut inner = v_flex().w(px(self.sidebar_w)).h_full().flex_shrink_0();

        let nav = self.nav.clone();
        let mut folders = self.folders.clone();
        folders.sort_by(|a, b| nat_cmp(&a.name, &b.name));
        let tags = self.tags.clone();
        let row_text_default = crate::palette::sidebar_row_text(&p);
        let accent = p.accent;
        let accent_soft = p.accent_soft;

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
                self.popup == Some(PopupKind::ImportMenu) && self.popup_anchor_left,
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
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.popup == Some(PopupKind::ImportMenu) && this.popup_anchor_left {
                        this.close_popup();
                    } else {
                        this.open_popup(PopupKind::ImportMenu, true);
                    }
                    cx.notify();
                }));

            let header_pill = h_flex()
                .h(px(28.))
                .p(px(2.))
                .gap(px(2.))
                .flex_shrink_0()
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(crate::palette::sidebar_pill(&p, fullscreen))
                .border_1()
                .border_color(p.border)
                .items_center()
                .shadow(pill_shadow(p.is_dark))
                .child(import_btn)
                .child(
                    self.capsule_icon_btn("side:collapse", IconName::PanelLeft, false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("side:collapse", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.set_sidebar_collapsed(true);
                            cx.notify();
                        })),
                );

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
            let slide = self.space_slide.value(Instant::now()).clamp(0., 1.);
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
                            mix(p.accent, muted, slide),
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
                                .child("剪藏"),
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
                            mix(muted, p.accent, slide),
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
                                .child("图像"),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.set_space(AppSpace::Gallery, window, cx);
                        })),
                );
            inner = inner.child(seg);
        }

        // —— 统一可滚动导航列表 ——
        let mut scroll = v_flex()
            .id("side-scroll")
            .flex_1()
            .min_h(px(0.))
            .px(px(10.))
            .gap(px(1.))
            .overflow_y_scrollbar();

        // 1. 系统导航组（按 剪藏 / 图库 空间切换）
        let sys_navs: &[(&str, IconName, NavSel)] = if self.space == AppSpace::Clips {
            &CLIPS_SYSTEM_NAVS
        } else {
            &GALLERY_SYSTEM_NAVS
        };
        for (label, icon, target) in sys_navs.iter().cloned() {
            let key = format!("nav:{label}");
            let selected = nav == target;
            let hover = self.hover_value(&key);
            let fg = if selected { p.text } else { row_text_default };
            let icon_fg = if selected {
                p.text
            } else {
                p.text_secondary
            };
            let count = match target {
                NavSel::Unread => Some(self.counts.unread),
                NavSel::Inbox => Some(self.counts.inbox),
                NavSel::All => Some(self.counts.all),
                NavSel::Highlighted => Some(self.counts.highlighted),
                NavSel::Uncategorized => Some(self.counts.uncategorized),
                NavSel::Archived => Some(self.counts.archived),
                NavSel::Trash => Some(self.counts.trashed),
                _ => None,
            };
            let always_count = matches!(
                target,
                NavSel::Inbox | NavSel::Archived | NavSel::Unread | NavSel::All
            );
            let nav_target = target.clone();
            let mut row = self
                .row_shell(&key, 0., selected, hover, fullscreen)
                .child(icon_el(icon, metrics::ICON_TOOLBAR, icon_fg))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                        .text_color(fg)
                        .child(label),
                )
                .children(count.filter(|c| *c > 0 || always_count).map(|c| {
                    div()
                        .text_size(px(12.))
                        .text_color(crate::palette::sidebar_section_text(&p))
                        .child(fmt_num(c))
                }))
                .on_hover(cx.listener({
                    let key = key.clone();
                    move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_nav(nav_target.clone(), window, cx);
                }));

            #[cfg(feature = "devtools")]
            if target == NavSel::Inbox {
                row = row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.sidebar_inbox_row.clone(),
                ));
            }

            scroll = scroll.child(row);
        }

        // 1.5 Quiet 仓库（仅图像空间）：通过「文件夹 + → 导入 Quiet 仓库…」加入的只读图库来源。
        // 支持多个仓库并存；目录失效时显示「失联」，右键只移除引用、绝不删 Quiet 文件。
        if self.space == AppSpace::Gallery && !self.quiet_repos.is_empty() {
            scroll = scroll.child(
                h_flex()
                    .id("nav:quiet-repos-header")
                    .mt(px(16.))
                    .mb(px(4.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .h(px(24.))
                    .items_center()
                    .justify_between()
                    .child(sidebar_section_label("Quiet 仓库", &p)),
            );
            let repos = self.quiet_repos.clone();
            for (repo_ix, repo) in repos.iter().enumerate() {
                let key = format!("nav:quiet-repo:{}", repo.id);
                let quiet_motion = self.quiet_hover_progress(&key, &repo.name);
                let selected = matches!(&nav, NavSel::QuietRepo(id) if id == &repo.id);
                let hover = self.hover_value(&key);
                let fg = if selected { p.text } else { row_text_default };
                let icon_fg = if selected {
                    p.text
                } else {
                    p.text_secondary
                };
                let count = self.quiet_repo_counts.get(&repo.id).copied();
                let browsing = selected
                    && (self.quiet_gallery_pending
                        || matches!(
                            self.quiet_gallery,
                            crate::ui::quiet_gallery_view::QuietGalleryPhase::Loading
                        ));
                let id_for_nav = repo.id.clone();
                let id_for_rclick = repo.id.clone();
                let name_for_rclick = repo.name.clone();
                let path_for_rclick = repo.path.clone();
                let mut row = self
                    .row_shell(&key, 0., selected, hover, fullscreen)
                    .child(quiet_row_icon_el(
                        metrics::ICON_TOOLBAR,
                        icon_fg,
                        quiet_motion,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                            .text_color(if repo.available { fg } else { p.text_tertiary })
                            .text_ellipsis()
                            .child(repo.name.clone()),
                    )
                    .when(!repo.available, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(p.danger)
                                .child("失联"),
                        )
                    })
                    .when(repo.available && count.is_some(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(crate::palette::sidebar_section_text(&p))
                                .child(fmt_num(count.unwrap_or_default())),
                        )
                    })
                    .when(repo.available && count.is_none() && browsing, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(crate::palette::sidebar_section_text(&p))
                                .child("…"),
                        )
                    })
                    .on_hover(cx.listener({
                        let key = key.clone();
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            this.set_quiet_row_hover(&key, *h, cx);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_nav(NavSel::QuietRepo(id_for_nav.clone()), window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.context_menu = Some(ContextMenu {
                                kind: ContextMenuKind::QuietRepo {
                                    id: id_for_rclick.clone(),
                                    name: name_for_rclick.clone(),
                                    path: path_for_rclick.clone(),
                                },
                                pos: ev.position,
                            });
                            #[cfg(feature = "devtools")]
                            {
                                this.dev_dirty = true;
                            }
                            cx.notify();
                        }),
                    );
                #[cfg(feature = "devtools")]
                if repo_ix == 0 {
                    row = row.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.sidebar_quiet_repo_first.clone(),
                    ));
                }
                // 首次导入的一次性入场：淡入 + 2px 轻位移；只改视觉，不占布局。
                let row = match self.quiet_enter_progress(&repo.id, &repo.name) {
                    Some(progress) => {
                        let (dy, opacity) = crate::motion::quiet_enter_frame(progress);
                        div()
                            .relative()
                            .top(px(dy))
                            .opacity(opacity)
                            .w_full()
                            .child(row)
                            .into_any_element()
                    }
                    None => row.into_any_element(),
                };
                scroll = scroll.child(row);
            }
        }

        // 2. 文件夹分组（拖文件夹到此标题可提回根目录；右侧 + 新建根文件夹）
        {
            let add_key = "nav:new-folder";
            let add_hover = self.hover_value(add_key);
            scroll = scroll.child(
                h_flex()
                    .id("nav:folders-header")
                    .mt(px(16.))
                    .mb(px(4.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .h(px(24.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .border_1()
                    .border_color(transparent())
                    .items_center()
                    .justify_between()
                    .drag_over::<DragFolder>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(|this, drag: &DragFolder, _, cx| {
                        this.bg.send(Job::MoveFolder {
                            id: drag.id.clone(),
                            new_parent: None,
                        });
                        this.show_notice(format!("已将「{}」移至根目录", drag.name));
                        cx.notify();
                    }))
                    .child(sidebar_section_label("文件夹", &p))
                    .child({
                        #[allow(unused_mut)]
                        let mut add_btn = div()
                            .id(add_key)
                            .w(px(22.))
                            .h(px(22.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(alpha_mul(p.hover, add_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::Plus,
                                metrics::ICON_ROW,
                                mix(crate::palette::sidebar_section_text(&p), p.text, add_hover),
                            ))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("nav:new-folder", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            // 「+」不再直接新建：弹出菜单（新建文件夹 / 导入 Quiet 仓库…），
                            // 菜单在点击位置打开，与右键菜单同一套定位与关闭机制。
                            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                this.close_popup();
                                this.quiet_bin_cache =
                                    Some(crate::quiet_cli::find_quiet_bin());
                                this.context_menu = Some(ContextMenu {
                                    kind: ContextMenuKind::FolderAdd,
                                    pos: ev.position(),
                                });
                                #[cfg(feature = "devtools")]
                                {
                                    this.dev_dirty = true;
                                }
                                cx.notify();
                            }));
                        #[cfg(feature = "devtools")]
                        {
                            add_btn = add_btn.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.sidebar_folder_add.clone(),
                            ));
                        }
                        add_btn
                    }),
            );
        }

        // 构建可折叠的文件夹树
        let mut tree: Vec<(String, String, usize, usize, bool, Option<String>)> = Vec::new();
        fn walk(
            folders: &[Folder],
            collapsed: &std::collections::HashSet<String>,
            parent: Option<&str>,
            depth: usize,
            out: &mut Vec<(String, String, usize, usize, bool, Option<String>)>,
        ) {
            for f in folders.iter().filter(|f| f.parent.as_deref() == parent) {
                let has_children = folders
                    .iter()
                    .any(|c| c.parent.as_deref() == Some(f.id.as_str()));
                out.push((
                    f.id.clone(),
                    f.name.clone(),
                    depth,
                    f.item_count,
                    has_children,
                    f.color.clone(),
                ));
                if has_children && !collapsed.contains(&f.id) {
                    walk(folders, collapsed, Some(f.id.as_str()), depth + 1, out);
                }
            }
        }
        walk(&folders, &self.collapsed_folders, None, 0, &mut tree);

        for (id, name, depth, count, has_children, color) in &tree {
            let key = format!("nav:folder:{id}");
            // 选中态派生自唯一条件状态（文件夹芯片），不再维护独立导航选中。
            let selected = self.conds.has_folder(id);
            let hover = self.hover_value(&key);
            let target = NavSel::Folder(id.clone());
            let indent = *depth as f32 * 14.0;
            let tint = folder_tint(color.as_deref(), id);
            let fg = if selected { p.text } else { row_text_default };
            let is_collapsed = self.collapsed_folders.contains(id);

            let id_for_toggle = id.clone();
            let id_for_drop_items = id.clone();
            let id_for_drop_folder = id.clone();
            let id_for_drop_ext = id.clone();
            let id_for_rclick = id.clone();
            let name_for_rclick = name.clone();
            let id_for_dbl = id.clone();
            let name_for_dbl = name.clone();
            let drag_payload = DragFolder {
                id: id.clone(),
                name: name.clone(),
            };

            // 折叠箭头只在有子文件夹时占位，并放在名称右侧、数量左侧，
            // 让所有行的左侧图标轴线与右侧数字列都保持对齐。
            let chevron = if *has_children {
                Some(
                    div()
                        .id(format!("nav:fold-exp:{id}"))
                        .w(px(18.))
                        .h(px(20.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(icon_el(
                            if is_collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            },
                            metrics::ICON_INLINE,
                            crate::palette::sidebar_section_text(&p),
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if !this.collapsed_folders.remove(&id_for_toggle) {
                                    this.collapsed_folders.insert(id_for_toggle.clone());
                                }
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                )
            } else {
                None
            };

            let id_for_icon = id.clone();
            let icon_key = format!("nav:folder-icon:{id}");
            let icon_hover = self.hover_value(&icon_key);

            let mut folder_row =
                self.row_shell(&key, indent, selected, hover, fullscreen)
                    .child(
                        // 左键点图标弹颜色浮层（不触发整行筛选）；hover 给图标一个极淡的圆角壳。
                        div()
                            .id(icon_key)
                            .w(px(SIDEBAR_ICON_SLOT))
                            .h(px(22.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .bg(alpha_mul(p.hover, icon_hover))
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, SIDEBAR_ICON_SLOT, tint))
                            .on_hover(cx.listener({
                                let key = format!("nav:folder-icon:{id}");
                                move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    // 复用右键菜单槽位弹「只含色板」的浮层：
                                    // Esc / 点外关闭 / 单键不穿透全部继承既有机制。
                                    this.context_menu = Some(
                                        crate::ui::overlay::folder_color_popover_menu(
                                            id_for_icon.clone(),
                                            ev.position,
                                        ),
                                    );
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                            .text_color(fg)
                            .text_ellipsis()
                            .child(name.clone()),
                    )
                    .children(chevron)
                    .when(*count > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(crate::palette::sidebar_section_text(&p))
                                .child(fmt_num(*count)),
                        )
                    })
                    // 1. 允许拖拽素材到此文件夹直接归类
                    .drag_over::<DragItems>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, drag: &DragItems, _, cx| {
                        this.add_items_to_folder(
                            drag.ids.clone(),
                            id_for_drop_items.clone(),
                            cx,
                        );
                    }))
                    // 2. 允许拖拽外部文件直接导入并归入此文件夹
                    .drag_over::<ExternalPaths>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                        let ps = paths.paths().to_vec();
                        this.drag_count = 0;
                        if !ps.is_empty() && this.lib.is_some() {
                            this.start_import_into(
                                vec![crate::api::ImportSource::Paths(ps)],
                                Some(id_for_drop_ext.clone()),
                            );
                        }
                        cx.notify();
                    }))
                    // 3. 允许拖动文件夹自身调整父子层级
                    .on_drag(drag_payload, move |d, offset, _, cx| {
                        cx.new(|_| DragGhost {
                            label: d.name.clone(),
                            icon: IconName::Folder,
                            accent,
                            pad: crate::drag_pill_pad(offset),
                        })
                    })
                    .drag_over::<DragFolder>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, drag: &DragFolder, _, cx| {
                        if drag.id != id_for_drop_folder {
                            this.bg.send(Job::MoveFolder {
                                id: drag.id.clone(),
                                new_parent: Some(id_for_drop_folder.clone()),
                            });
                            this.collapsed_folders.remove(&id_for_drop_folder);
                            cx.notify();
                        }
                    }))
                    .on_hover(cx.listener({
                        let key = key.clone();
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            if ev.click_count >= 2 {
                                this.open_rename_folder_dialog(
                                    id_for_dbl.clone(),
                                    name_for_dbl.clone(),
                                    window,
                                    cx,
                                );
                            } else {
                                this.set_nav(target.clone(), window, cx);
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.context_menu = Some(ContextMenu {
                                kind: ContextMenuKind::Folder {
                                    id: id_for_rclick.clone(),
                                    name: name_for_rclick.clone(),
                                },
                                pos: ev.position,
                            });
                            cx.notify();
                        }),
                    );
            #[cfg(feature = "devtools")]
            if tree.first().map(|t| t.0.as_str()) == Some(id.as_str()) {
                folder_row = folder_row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.sidebar_folder_first.clone(),
                ));
            }
            scroll = scroll.child(folder_row);
        }

        // 3. 标签分组（支持右侧 + 新建标签、拖素材到标签行一键打标、右键删除、超 10 个展开/收起）
        {
            let add_tag_key = "nav:new-tag";
            let add_tag_hover = self.hover_value(add_tag_key);
            scroll = scroll.child(
                h_flex()
                    .id("nav:tags-header")
                    .mt(px(16.))
                    .mb(px(4.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .h(px(24.))
                    .items_center()
                    .justify_between()
                    .child(sidebar_section_label("标签", &p))
                    .child(
                        div()
                            .id(add_tag_key)
                            .w(px(22.))
                            .h(px(22.))
                            .rounded(px(crate::palette::RADIUS_CHIP))
                            .bg(alpha_mul(p.hover, add_tag_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::Plus,
                                metrics::ICON_ROW,
                                mix(crate::palette::sidebar_section_text(&p), p.text, add_tag_hover),
                            ))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("nav:new-tag", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_new_tag_dialog(window, cx);
                            })),
                    ),
            );
        }

        let shown = if self.tags_expanded {
            tags.len()
        } else {
            tags.len().min(10)
        };
        for (tag_ix, tc) in tags.iter().take(shown).enumerate() {
            let key = format!("nav:tag:{}", tc.name);
            // 选中态派生自唯一条件状态（标签芯片），点一次加芯片、再点一次移除。
            let selected = self.conds.has_tag(&tc.name);
            let hover = self.hover_value(&key);
            let target = NavSel::Tag(tc.name.clone());
            let name = tc.name.clone();
            let name_for_drop = tc.name.clone();
            let name_for_rclick = tc.name.clone();
            let count = tc.count;
            let fg = if selected { p.text } else { row_text_default };
            scroll = scroll.child(
                self.row_shell(&key, 0., selected, hover, fullscreen)
                    .child(
                        div()
                            .w(px(SIDEBAR_ICON_SLOT))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(
                                IconName::Hash,
                                metrics::ICON_ROW,
                                if selected {
                                    p.accent
                                } else {
                                    crate::palette::sidebar_section_text(&p)
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                            .text_color(fg)
                            .text_ellipsis()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(crate::palette::sidebar_section_text(&p))
                            .child(fmt_num(count)),
                    )
                    .drag_over::<DragItems>(move |s, _, _, _| {
                        s.bg(accent_soft).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, drag: &DragItems, _, cx| {
                        this.add_tag_to_items(drag.ids.clone(), name_for_drop.clone(), cx);
                    }))
                    .on_hover(cx.listener({
                        let key = key.clone();
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.context_menu = Some(ContextMenu {
                                kind: ContextMenuKind::Tag(name_for_rclick.clone()),
                                pos: ev.position,
                            });
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_nav(target.clone(), window, cx);
                    }))
                    .when(tag_ix == 0, |d| {
                        #[cfg(feature = "devtools")]
                        {
                            d.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.sidebar_tag_first.clone(),
                            ))
                        }
                        #[cfg(not(feature = "devtools"))]
                        {
                            d
                        }
                    }),
            );
        }
        if tags.len() > 10 {
            let more_key = "nav:tags-more";
            let more_hover = self.hover_value(more_key);
            let expanded = self.tags_expanded;
            let label = if expanded {
                "收起标签".to_string()
            } else {
                format!("展开其余 {} 个标签…", tags.len() - shown)
            };
            scroll = scroll.child(
                div()
                    .id(more_key)
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, more_hover))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .cursor_pointer()
                    .child(label)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("nav:tags-more", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.tags_expanded = !expanded;
                        cx.notify();
                    })),
            );
        }

        scroll = scroll.child(div().h(px(12.)).flex_shrink_0());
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
                        .child("回收站"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(crate::palette::sidebar_section_text(&p))
                        .child(fmt_num(self.counts.trashed)),
                )
                .drag_over::<DragItems>(move |s, _, _, _| s.bg(danger_soft).border_color(danger))
                .on_drop(cx.listener(|this, drag: &DragItems, _, cx| {
                    this.trash_items(drag.ids.clone(), cx);
                }))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("nav:回收站", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.context_menu = Some(ContextMenu {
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
        if self.whats_new_open {
            inner = inner.child(self.render_whats_new_card(window, cx));
        }

        // —— 更新入口：主题/设置按钮正上方的 32px 胶囊（发现新版才出现） ——
        if let Some(entry) = self.render_update_entry(cx) {
            inner = inner.child(div().px(px(10.)).pb(px(6.)).child(entry));
        }

        // —— 底部极简栏：库切换 + 主题切钮 + 设置入口 ——
        {
            let key = "nav:library";
            let hover = self.hover_value(key);
            let name = self
                .lib
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_else(|| "打开图库".to_string());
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
                    .px(px(10.))
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .child(
                        div()
                            .id(key)
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(8.))
                            .bg(alpha_mul(p.hover, hover))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::Folders,
                                metrics::ICON_TOOLBAR,
                                p.text_secondary,
                            ))
                            .child(
                                div()
                                    .max_w(px(108.))
                                    .text_size(px(metrics::TEXT_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_secondary)
                                    .text_ellipsis()
                                    .child(name),
                            )
                            .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("nav:library", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_welcome(true);
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(2.))
                            .items_center()
                            .child(
                                div()
                                    .id(theme_key)
                                    .w(px(28.))
                                    .h(px(28.))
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
                                        cx.notify();
                                    }))
                                    // macOS 把「激活非前台窗口」的首次点击标记为聚焦点击
                                    // （first_mouse），按 down 立即处理，避免等待 click 配对时
                                    // 因窗口激活触发的重绘而丢掉这一次切换。
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            this.cycle_theme(cx);
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .id(settings_key)
                                    .w(px(28.))
                                    .h(px(28.))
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
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_settings(
                                            crate::ui::settings_modal::SettingsTab::Extension,
                                            cx,
                                        );
                                    })),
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

    /// 侧栏底部 32px 更新胶囊：发现新版时淡蓝底 + 蓝字 + 右侧「更新」；下载开始后
    /// 自动收敛为中性胶囊，只在胶囊内保留 2px 细进度；校验 / 安装 / 重启同款中性样式；
    /// 失败或待手动安装时整体可点，打开安装包位置。深浅色均无阴影 / 渐变 / 发光。
    fn render_update_entry(&mut self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let model = update::pill_model(&self.update_state)?;
        let p = self.palette;
        let available = matches!(self.update_state, update::State::Available(_));
        let actionable = !matches!(
            self.update_state,
            update::State::Installing { .. } | update::State::Restarting { .. }
        );
        let hover = self.hover_value("update:entry");
        let (available_bg, available_fg) = if p.is_dark {
            (
                alpha_mul(hsla(217. / 360., 0.90, 0.58, 1.), 0.22),
                hsla(216. / 360., 1.0, 0.80, 1.),
            )
        } else {
            (rgb(0xE8F0FE).into(), rgb(0x1B53CF).into())
        };
        let (bg, fg) = if available {
            (mix(available_bg, available_fg, hover * 0.08), available_fg)
        } else {
            let neutral = if p.is_dark {
                mix(p.raised, p.sidebar, 0.50 + hover * 0.2)
            } else {
                mix(p.sidebar, p.canvas, 0.42 + hover * 0.2)
            };
            (neutral, p.text_secondary)
        };
        let action = model.action.clone();
        let mut capsule = div()
            .id("update:entry")
            .relative()
            .h(px(32.))
            .w_full()
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(bg)
            .when(!available, |d| d.border_1().border_color(p.border))
            .flex()
            .items_center()
            .px(px(12.))
            .gap(px(8.))
            .when(actionable, |d| {
                d.cursor_pointer().on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| match &action {
                        update::PillAction::Download => this.download_update(cx),
                        update::PillAction::OpenSettings => {
                            this.open_settings(
                                crate::ui::settings_modal::SettingsTab::General,
                                cx,
                            );
                        }
                        update::PillAction::Reveal(path) => {
                            update::reveal_installer(path);
                            cx.notify();
                        }
                    },
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(model.text),
            )
            .when_some(model.trailing, |d, trailing| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if available { available_fg } else { p.text_tertiary })
                        .child(trailing),
                )
            })
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("update:entry", if *h { 1. } else { 0. });
                cx.notify();
            }));
        if let Some(fraction) = model.progress {
            capsule = capsule.child(
                div()
                    .absolute()
                    .left(px(12.))
                    .right(px(12.))
                    .bottom(px(5.))
                    .h(px(2.))
                    .rounded(px(1.))
                    .overflow_hidden()
                    .bg(alpha_mul(p.divider, 0.8))
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction.clamp(0.0, 1.0)))
                            .rounded(px(1.))
                            .bg(alpha_mul(p.accent, 0.72)),
                    ),
            );
        }
        Some(capsule.into_any_element())
    }

    /// 侧栏底部「新版本亮点」卡片：内嵌、可滚动、带底部渐隐，绝不遮挡正文。
    fn render_whats_new_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let release = crate::whats_new::current_release();
        let version = release
            .map(|release| release.version)
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        let close_hover = self.hover_value("whatsnew:close");
        // 最高占侧栏 46%，长清单在卡内滚动，导航区自动让出高度。
        let max_h = (self.viewport_h * 0.46).clamp(190.0, 340.0);
        let scroll = self.whats_new_scroll.clone();
        // 首次渲染时 max_offset 还没测量到，延后一帧通知，按真实高度决定是否渐变。
        if release.is_some() && !self.whats_new_measured {
            self.whats_new_measured = true;
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        let fade = release.is_some()
            && crate::whats_new::fade_visible(
                f32::from(scroll.max_offset().y),
                f32::from(scroll.offset().y),
            );

        let mut list = v_flex()
            .id("whatsnew-scroll")
            .flex_1()
            .min_h(px(0.))
            .gap(px(8.))
            .pr(px(4.))
            .overflow_y_scroll()
            .track_scroll(&scroll);
        if let Some(release) = release {
            // 更新卡只列标题、不设条数上限，超长在卡内滚动；完整说明留在设置里的版本历史。
            for highlight in release.highlights {
                list = list.child(
                    h_flex()
                        .items_start()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .line_height(relative(metrics::LH_BODY))
                                .text_color(p.text_tertiary)
                                .child("·"),
                        )
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(relative(metrics::LH_BODY))
                                .text_color(p.text_secondary)
                                .child(highlight.title),
                        ),
                );
            }
        }

        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden();
        if release.is_some() {
            body = body.child(list).vertical_scrollbar(&scroll);
            if fade {
                body = body.child(
                    div()
                        .absolute()
                        .left_0()
                        .right(px(8.))
                        .bottom_0()
                        .h(px(24.))
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(alpha_mul(p.raised, 0.0), 0.0),
                            linear_color_stop(p.raised, 1.0),
                        )),
                );
            }
        } else {
            // 手动唤出但当前版本还没登记亮点：给一句轻提示，不能点完毫无反馈。
            body = body.child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .line_height(relative(metrics::LH_BODY))
                    .text_color(p.text_tertiary)
                    .child("这一版还没有整理更新亮点。"),
            );
        }

        v_flex()
            .mx(px(10.))
            .my(px(6.))
            .p(px(10.))
            .pb(px(8.))
            .gap(px(6.))
            .max_h(px(max_h))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.card_border)
            .shadow(card_shadow(p.is_dark))
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(metrics::TEXT_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(if release.is_some() {
                                format!("新版本 v{}", version)
                            } else {
                                "版本更新".to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("whatsnew:close")
                            .w(px(22.))
                            .h(px(22.))
                            .flex_shrink_0()
                            .rounded(px(crate::palette::RADIUS_CONTROL))
                            .bg(alpha_mul(p.hover, close_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::X,
                                metrics::ICON_INLINE,
                                mix(p.text_tertiary, p.text, close_hover),
                            ))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("whatsnew:close", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.dismiss_whats_new(cx);
                            })),
                    ),
            )
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{SIDEBAR_ICON_SLOT, SIDEBAR_ROW_GAP, SIDEBAR_ROW_PAD};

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
}
