//! iCloud 照片详情看图顶栏（`docs/design/icloud-detail-header-compare.html` 改后方案）。
//!
//! 只在 iCloud 照片（Apple 静态图片）详情生效：左侧返回 + 标题/计数，中间缩放胶囊
//! （减 / 倍率下拉 / 加），右侧照片工具胶囊（实况 / 独立对照窗 / 文件夹 / 更多 / 信息栏）。
//! 窄窗按容器宽度收纳进「更多」，信息栏始终可见；全部外观取共享 `palette` / `pill` 原语。

use super::*;
use crate::ui::metrics;
use crate::ui::shared::pill::{pill_button_bg, pill_icon_fg};
use crate::ui::tooltip::TipPlacement;
use crate::ui::widgets::{
    pill_group_with_bg, pill_icon_btn_shell, pill_single_group_with_bg,
    pill_single_icon_btn_shell, with_icon_tip,
};
use crate::DetailHeaderMenu;
use gpui_kit::assets::IconName;

pub(super) const TIP_GROUP: &str = "preview";

#[derive(Clone)]
pub(super) struct DetailHeaderFocus {
    pub(super) back: FocusHandle,
    pub(super) zoom_out: FocusHandle,
    pub(super) ratio: FocusHandle,
    pub(super) zoom_in: FocusHandle,
    pub(super) live: FocusHandle,
    pub(super) compare: FocusHandle,
    pub(super) reveal: FocusHandle,
    pub(super) more: FocusHandle,
    pub(super) info: FocusHandle,
    pub(super) row_fit: FocusHandle,
    pub(super) row_actual: FocusHandle,
    pub(super) row_live: FocusHandle,
    pub(super) row_compare: FocusHandle,
    pub(super) row_reveal: FocusHandle,
}

impl DetailHeaderFocus {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            back: cx.focus_handle(),
            zoom_out: cx.focus_handle(),
            ratio: cx.focus_handle(),
            zoom_in: cx.focus_handle(),
            live: cx.focus_handle(),
            compare: cx.focus_handle(),
            reveal: cx.focus_handle(),
            more: cx.focus_handle(),
            info: cx.focus_handle(),
            row_fit: cx.focus_handle(),
            row_actual: cx.focus_handle(),
            row_live: cx.focus_handle(),
            row_compare: cx.focus_handle(),
            row_reveal: cx.focus_handle(),
        }
    }
}

#[derive(Clone)]
pub(super) enum HeaderMenuAction {
    Fit,
    Actual,
    Live(usize),
    Compare(usize),
    Reveal(PreviewReveal),
}

#[derive(Clone)]
pub(super) struct MenuRow {
    pub(super) handle: FocusHandle,
    pub(super) action: HeaderMenuAction,
}

impl AppView {
    /// 当前详情下标是否走 iCloud 照片看图顶栏（仅 Apple 静态图片；视频沿用原布局）。
    pub(crate) fn icloud_detail_header_applies(&self, index: usize) -> bool {
        self.preview_source() == PreviewSource::Quiet
            && self
                .quiet
                .flat
                .get(index)
                .is_some_and(|image| image.is_apple_photo() && !image.is_video)
    }

    /// 当前详情是否应使用 iCloud 顶栏（给画布几何兜底与渲染共用）。
    pub(crate) fn icloud_detail_header_active(&self) -> bool {
        let Some(ov) = self.modal.overlay.as_ref() else {
            return false;
        };
        ov.mode == PreviewMode::Detail && self.icloud_detail_header_applies(ov.index)
    }

    pub(crate) fn detail_header_menu(&self) -> Option<DetailHeaderMenu> {
        self.modal
            .overlay
            .as_ref()
            .and_then(|ov| ov.detail_header_menu)
    }

    pub(crate) fn set_detail_header_menu(&mut self, menu: Option<DetailHeaderMenu>) {
        if let Some(ov) = &mut self.modal.overlay {
            ov.detail_header_menu = menu;
            if menu.is_none() {
                ov.detail_header_menu_focus = None;
            }
        }
    }

    pub(crate) fn open_detail_header_menu(
        &mut self,
        menu: DetailHeaderMenu,
        trigger: FocusHandle,
    ) {
        if let Some(ov) = &mut self.modal.overlay {
            ov.detail_header_menu = Some(menu);
            ov.detail_header_menu_focus = Some(trigger);
        }
    }

    pub(crate) fn close_detail_header_menu(&mut self) {
        self.set_detail_header_menu(None);
    }

    /// 渲染 iCloud 照片详情顶栏（仅在 `icloud_detail_header_applies` 时调用）。
    pub(crate) fn render_icloud_detail_header(
        &mut self,
        index: usize,
        total: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let caps = crate::platform::caps();
        let inspector_open = !self.chrome.inspector_state.collapsed();
        let sidebar_w = self.chrome.sidebar_spring.value.max(0.0);
        let (safe_left, safe_right) = detail_toolbar_pads_with(
            caps.is_macos,
            caps.window_controls_on_right,
            sidebar_w,
            inspector_open,
            ICLOUD_DETAIL_PAD_X,
        );
        let usable_w = (self.collection.content_w
            - (safe_left - ICLOUD_DETAIL_PAD_X).max(0.0)
            - (safe_right - ICLOUD_DETAIL_PAD_X).max(0.0))
        .max(0.0);
        let layout = plan_icloud_detail_header(usable_w);
        let (pad_left, pad_right) = detail_toolbar_pads_with(
            caps.is_macos,
            caps.window_controls_on_right,
            sidebar_w,
            inspector_open,
            layout.pad_x,
        );

        let focus_entity = window.use_keyed_state(
            "detail:icloud-header:focus",
            cx,
            |_, cx| DetailHeaderFocus::new(cx),
        );
        let focus = focus_entity.read(cx).clone();
        let menu_open = self.detail_header_menu();
        let has_live = self.live_preview_target(index).is_some();
        let reveal = self.preview_reveal_target(index);
        let has_reveal = reveal.is_some();
        let (inline_tools, more_tools) =
            icloud_detail_tool_placement(layout.collapse_tools, has_live, has_reveal);

        // 左：返回单钮胶囊 + 标题（省略）/计数。
        let back_focus = focus.back.clone();
        let back_inner = pill_single_icon_btn_shell(
            "detail:back",
            IconName::ChevronLeft,
            false,
            true,
            self.hover_value("detail:back"),
            &p,
        )
        .track_focus(&back_focus)
        .tab_index(0)
        .focus_visible(move |s| s.bg(p.accent_soft))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("detail:back", if *h { 1. } else { 0. });
            if *h {
                this.tip_enter(TIP_GROUP, "detail:back");
            } else {
                this.tip_leave(TIP_GROUP, "detail:back");
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press(TIP_GROUP, "detail:back");
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            this.close_detail_header_menu();
            this.close_preview();
            this.grid_focus.focus(window, cx);
            cx.notify();
        }));
        let back_btn = with_icon_tip(
            back_inner,
            &p,
            self.active_tip(),
            "detail:back",
            TipPlacement::BelowLeft,
            crate::i18n::t("返回照片库"),
            None,
        );
        let back_group = pill_single_group_with_bg(&p, p.canvas)
            .flex_shrink_0()
            .child(back_btn);

        let mut left = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .items_center()
            .gap(px(layout.left_gap))
            .child(back_group);
        if !layout.hide_title {
            let title = self.preview_title(index);
            let mut title_box = h_flex()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .items_center()
                .gap(px(layout.title_gap))
                .window_control_area(WindowControlArea::Drag)
                .child(
                    div()
                        .min_w(px(0.))
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(ICLOUD_DETAIL_TITLE_FONT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(title),
                );
            if !layout.hide_count {
                title_box = title_box.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(ICLOUD_DETAIL_COUNT_FONT))
                        .text_color(p.text_tertiary)
                        .child(format!("{} / {}", index + 1, total)),
                );
            }
            left = left.child(title_box);
        }

        // 中：缩放胶囊（减 / 倍率下拉 / 加；禁用态跟随查看器真实上下限）。
        let (can_zoom_out, can_zoom_in) = self
            .viewer_viewport(crate::ui::image_viewer::ViewerSurface::Overlay)
            .map(|vp| {
                let scale = self.viewer_scale(crate::ui::image_viewer::ViewerSurface::Overlay, &vp);
                // 1:1 在小图上恰好等于适应倍率时仍已到缩放下限，缩小键保持禁用。
                icloud_zoom_controls_state(
                    self.overlay_is_fit() || vp.is_at_fit(scale),
                    scale,
                    vp.max_scale(),
                )
            })
            .unwrap_or((false, false));
        let zoom_out_focus = focus.zoom_out.clone();
        let zoom_out = self
            .icloud_header_button(
                "detail:zoom-out",
                IconName::Minus,
                false,
                can_zoom_out,
                &zoom_out_focus,
                TipPlacement::BelowLeft,
                crate::i18n::t("缩小"),
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if !can_zoom_out {
                    return;
                }
                this.close_detail_header_menu();
                zoom_out_focus.focus(window, cx);
                this.overlay_zoom_step(false);
                cx.notify();
            }));
        let zoom_in_focus = focus.zoom_in.clone();
        let zoom_in = self
            .icloud_header_button(
                "detail:zoom-in",
                IconName::Plus,
                false,
                can_zoom_in,
                &zoom_in_focus,
                TipPlacement::BelowRight,
                crate::i18n::t("放大"),
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if !can_zoom_in {
                    return;
                }
                this.close_detail_header_menu();
                zoom_in_focus.focus(window, cx);
                this.overlay_zoom_step(true);
                cx.notify();
            }));

        let zoom_text = self.overlay_zoom_text();
        let ratio_hover = self.hover_value("detail:zoom-ratio");
        let ratio_fg = pill_icon_fg(false, true, ratio_hover, &p);
        let ratio_bg = pill_button_bg(false, true, ratio_hover, &p);
        let ratio_focus = focus.ratio.clone();
        let ratio_click_focus = focus.ratio.clone();
        let row_fit_focus = focus.row_fit.clone();
        let ratio_btn = h_flex()
            .id("detail:zoom-ratio")
            .flex_shrink_0()
            .h(px(metrics::TOOLBAR_PILL_BTN_H))
            .w(px(layout.ratio_w))
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(ratio_bg)
            .items_center()
            .justify_center()
            .gap(px(metrics::SPACE_4))
            .cursor_pointer()
            .text_size(px(metrics::TEXT_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ratio_fg)
            .whitespace_nowrap()
            .track_focus(&ratio_focus)
            .tab_index(0)
            .focus_visible(move |s| s.bg(p.accent_soft))
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(zoom_text),
            )
            .child(icon_el(
                IconName::ChevronDown,
                metrics::ICON_INLINE,
                ratio_fg,
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("detail:zoom-ratio", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter(TIP_GROUP, "detail:zoom-ratio");
                } else {
                    this.tip_leave(TIP_GROUP, "detail:zoom-ratio");
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press(TIP_GROUP, "detail:zoom-ratio");
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if this.detail_header_menu() == Some(DetailHeaderMenu::Zoom) {
                    this.close_detail_header_menu();
                    ratio_click_focus.focus(window, cx);
                } else {
                    this.open_detail_header_menu(
                        DetailHeaderMenu::Zoom,
                        ratio_click_focus.clone(),
                    );
                    row_fit_focus.focus(window, cx);
                }
                cx.notify();
            }));
        let ratio_btn = with_icon_tip(
            ratio_btn,
            &p,
            self.active_tip(),
            "detail:zoom-ratio",
            TipPlacement::BelowLeft,
            crate::i18n::t("选择缩放比例"),
            None,
        );
        let (zoom_menu, zoom_rows) = if menu_open == Some(DetailHeaderMenu::Zoom) {
            let (panel, rows) = self.build_zoom_menu(&focus, &ratio_focus, cx);
            (Some(panel), rows)
        } else {
            (None, Vec::new())
        };
        let mut ratio_wrap = div()
            .id("detail:zoom-anchor")
            .relative()
            .flex_shrink_0()
            .child(ratio_btn);
        if let Some(panel) = zoom_menu {
            ratio_wrap = ratio_wrap.child(crate::ui::menu::anchored_menu(panel));
        }
        let ratio_wrap = Self::capture_icloud_menu_keys(
            ratio_wrap,
            DetailHeaderMenu::Zoom,
            focus.ratio.clone(),
            focus.row_fit.clone(),
            zoom_rows,
            cx,
        );
        let zoom_group = pill_group_with_bg(&p, p.canvas)
            .flex_shrink_0()
            .child(zoom_out)
            .child(ratio_wrap)
            .child(zoom_in);

        // 右：照片工具胶囊；窄窗隐藏工具组并把它们收进「更多」，信息栏始终可见。
        let mut right = pill_group_with_bg(&p, p.canvas).flex_shrink_0();

        let more_slot = if !more_tools.is_empty() {
            let more_focus = focus.more.clone();
            let more_click_focus = focus.more.clone();
            let first_tools_row = if has_live {
                focus.row_live.clone()
            } else {
                focus.row_compare.clone()
            };
            let first_tools_click = first_tools_row.clone();
            let active = menu_open == Some(DetailHeaderMenu::Tools);
            let more_btn = pill_icon_btn_shell(
                "detail:more",
                IconName::Ellipsis,
                active,
                true,
                self.hover_value("detail:more"),
                &p,
            )
            .flex_shrink_0()
            .track_focus(&more_focus)
            .tab_index(0)
            .focus_visible(move |s| s.bg(p.accent_soft))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("detail:more", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter(TIP_GROUP, "detail:more");
                } else {
                    this.tip_leave(TIP_GROUP, "detail:more");
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press(TIP_GROUP, "detail:more");
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if this.detail_header_menu() == Some(DetailHeaderMenu::Tools) {
                    this.close_detail_header_menu();
                    more_click_focus.focus(window, cx);
                } else {
                    this.open_detail_header_menu(
                        DetailHeaderMenu::Tools,
                        more_click_focus.clone(),
                    );
                    first_tools_click.focus(window, cx);
                }
                cx.notify();
            }));
            let more_btn = with_icon_tip(
                more_btn,
                &p,
                self.active_tip(),
                "detail:more",
                TipPlacement::BelowRight,
                crate::i18n::t("更多操作"),
                None,
            );
            let (tools_menu, tools_rows) = if active {
                let (panel, rows) = self.build_tools_menu(index, &focus, &more_focus, cx);
                (Some(panel), rows)
            } else {
                (None, Vec::new())
            };
            let mut more_wrap = div()
                .id("detail:more-anchor")
                .relative()
                .flex_shrink_0()
                .child(more_btn);
            if let Some(panel) = tools_menu {
                more_wrap = more_wrap.child(crate::ui::menu::anchored_menu(panel));
            }
            let more_wrap = Self::capture_icloud_menu_keys(
                more_wrap,
                DetailHeaderMenu::Tools,
                more_focus,
                first_tools_row,
                tools_rows,
                cx,
            );
            Some(more_wrap)
        } else {
            None
        };
        let mut more_slot = more_slot;

        for tool in inline_tools {
            match tool {
                IcloudDetailTool::Live => {
                    if let Some(btn) = self.icloud_live_button(index, &focus.live, cx) {
                        right = right.child(btn);
                    }
                }
                IcloudDetailTool::Compare => {
                    let handle = focus.compare.clone();
                    let click_handle = focus.compare.clone();
                    let source = self.preview_source();
                    let btn = self
                        .icloud_header_button(
                            "detail:compare",
                            IconName::AppWindow,
                            false,
                            true,
                            &handle,
                            TipPlacement::BelowRight,
                            crate::i18n::t("在独立对照窗中打开"),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_detail_header_menu();
                            click_handle.focus(window, cx);
                            let anchor = crate::ui::compare_window::window_center_global(window);
                            this.open_compare_window_for_preview_source(
                                source,
                                index,
                                Some(anchor),
                                cx,
                            );
                            cx.notify();
                        }));
                    right = right.child(btn);
                }
                IcloudDetailTool::Reveal => {
                    let Some(target) = reveal.clone() else {
                        continue;
                    };
                    let handle = focus.reveal.clone();
                    let click_handle = focus.reveal.clone();
                    let click_target = target.clone();
                    let btn = self
                        .icloud_header_button(
                            "detail:reveal",
                            IconName::FolderOpen,
                            false,
                            true,
                            &handle,
                            TipPlacement::BelowRight,
                            crate::i18n::t("在文件夹中显示"),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_detail_header_menu();
                            click_handle.focus(window, cx);
                            this.reveal_preview_target(click_target.clone());
                            cx.notify();
                        }));
                    right = right.child(btn);
                }
                IcloudDetailTool::Info => {
                    if let Some(more) = more_slot.take() {
                        right = right.child(more);
                    }
                    let handle = focus.info.clone();
                    let click_handle = focus.info.clone();
                    let icon = if inspector_open {
                        IconName::PanelRight
                    } else {
                        IconName::PanelRightClose
                    };
                    let btn = self
                        .icloud_header_button(
                            "detail:inspector",
                            icon,
                            inspector_open,
                            true,
                            &handle,
                            TipPlacement::BelowRight,
                            crate::i18n::t("信息栏"),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_detail_header_menu();
                            click_handle.focus(window, cx);
                            this.toggle_inspector();
                            cx.notify();
                        }));
                    right = right.child(btn);
                }
            }
        }
        if let Some(more) = more_slot.take() {
            right = right.child(more);
        }

        h_flex()
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(ICLOUD_DETAIL_BAR_H))
            .pl(px(pad_left))
            .pr(px(pad_right))
            .gap(px(layout.gap))
            .items_center()
            .whitespace_nowrap()
            .bg(p.canvas)
            .child(left)
            .child(zoom_group)
            .child(right)
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(p.divider),
            )
    }

    /// 下拉菜单展开时的内容区外点遮罩：只收当前浮层并还焦触发钮，不激活背后的画布/胶片条。
    pub(crate) fn render_icloud_header_dismiss_layer(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        self.detail_header_menu()?;
        let trigger = self
            .modal
            .overlay
            .as_ref()
            .and_then(|ov| ov.detail_header_menu_focus.clone())?;
        let left_trigger = trigger.clone();
        let right_trigger = trigger;
        Some(
            div()
                .absolute()
                .top(px(ICLOUD_DETAIL_BAR_H))
                .left_0()
                .right_0()
                .bottom_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_detail_header_menu();
                        left_trigger.focus(window, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_detail_header_menu();
                        right_trigger.focus(window, cx);
                        cx.notify();
                    }),
                )
                .on_scroll(|_, _, cx| cx.stop_propagation()),
        )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_icloud_detail_header_tests.rs"]
mod tests;
