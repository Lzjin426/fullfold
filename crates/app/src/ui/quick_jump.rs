//! ⌘J 全局快捷跳转浮层：居中上方轻量面板，复用共享浮层表面、弹窗阴影、
//! 图标与排印原语；只做目的地跳转，不承载任何数据写操作。

use gpui_kit::ScrollHandle;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::StatefulInteractiveElement as _;
use gpui_kit::*;

use crate::palette::{Palette, RADIUS_CONTROL, RADIUS_DIALOG, alpha_mul, transparent};
use crate::state::quick_jump::{
    JumpTarget, QUICK_JUMP_ROW_H, QUICK_JUMP_SECTION_H, QuickJumpController,
};
use crate::ui::metrics;
use crate::ui::widgets::{floating_surface, icon_el, sep, t_body, t_caption};
use crate::*;

/// 浮层顶部锚点：与全局搜索面板共用同一上沿，切换 `⌘K` / `⌘J` 不跳位。
pub(crate) const QUICK_JUMP_TOP: f32 = crate::ui::search_panel::SEARCH_PANEL_TOP_ANCHOR;
pub(crate) const QUICK_JUMP_HEADER_H: f32 = 56.0;
pub(crate) const QUICK_JUMP_FOOTER_H: f32 = 32.0;
const QUICK_JUMP_WIDTH_MAX: f32 = 560.0;
const QUICK_JUMP_WIDTH_MIN: f32 = 280.0;

/// 浮层几何：宽度随窄窗收缩，正文高度受视口与固定头尾约束。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct QuickJumpLayout {
    pub width: f32,
    pub top: f32,
    pub max_h: f32,
    pub body_max_h: f32,
}

pub(crate) fn quick_jump_layout(viewport_w: f32, viewport_h: f32) -> QuickJumpLayout {
    let width = (viewport_w - 24.0).clamp(QUICK_JUMP_WIDTH_MIN, QUICK_JUMP_WIDTH_MAX);
    let top = QUICK_JUMP_TOP;
    let available = (viewport_h - top - 24.0).max(200.0);
    let max_h = available.min(540.0);
    let chrome = QUICK_JUMP_HEADER_H + QUICK_JUMP_FOOTER_H + 2.0;
    let body_max_h = (max_h - chrome).max(96.0);
    QuickJumpLayout {
        width,
        top,
        max_h,
        body_max_h,
    }
}

/// 浮层运行时状态（GPUI 输入实体 + 纯状态机控制器 + 归还焦点句柄）。
pub(crate) struct QuickJumpOverlay {
    pub(crate) input: Entity<InputState>,
    pub(crate) controller: QuickJumpController,
    pub(crate) return_focus: Option<FocusHandle>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) _sub: Subscription,
}

fn target_icon(target: &JumpTarget, selected: bool, p: &Palette, app_folders: &[Folder]) -> (IconName, Hsla) {
    let color = if selected {
        p.accent
    } else {
        match target {
            JumpTarget::Folder { id, .. } => crate::folder_tint_for(app_folders, id),
            _ => p.text_secondary,
        }
    };
    let icon = match target {
        JumpTarget::Inbox => IconName::Inbox,
        JumpTarget::All => IconName::BookOpen,
        JumpTarget::Archived => IconName::Archive,
        JumpTarget::Folder { .. } => IconName::Folder,
        JumpTarget::Tag { .. } => IconName::Tag,
        JumpTarget::Repo(_) => IconName::Globe,
        JumpTarget::Space(AppSpace::Gallery) => IconName::Images,
        JumpTarget::Space(AppSpace::Clips) => IconName::Image,
    };
    (icon, color)
}

impl AppView {
    /// 渲染 ⌘J 浮层；未打开返回 `None`。
    pub fn render_quick_jump(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let overlay = self.navigation.quick_jump.as_ref()?;
        let input = overlay.input.clone();
        let scroll = overlay.scroll.clone();
        let view = overlay.controller.view().clone();
        let layout = quick_jump_layout(self.viewport_w, self.viewport_h);
        let folders = self.collection.folders.clone();
        let query_active = !view.query.trim().is_empty();

        let header = h_flex()
            .flex_shrink_0()
            .h(px(QUICK_JUMP_HEADER_H))
            .px(px(18.))
            .gap(px(10.))
            .items_center()
            .child(icon_el(
                IconName::Search,
                metrics::ICON_TOOLBAR,
                p.text_tertiary,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        Input::new(&input)
                            .appearance(false)
                            .px(px(0.))
                            .py(px(0.))
                            .h(px(34.))
                            .line_height(px(24.))
                            .text_size(px(15.)),
                    ),
            );

        let mut sections = v_flex().w_full().py(px(6.));
        let mut row_ix = 0usize;
        for section in &view.sections {
            if !section.title.is_empty() {
                sections = sections.child(
                    h_flex()
                        .h(px(QUICK_JUMP_SECTION_H))
                        .px(px(16.))
                        .items_center()
                        .child(
                            t_caption()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_tertiary)
                                .child(section.title.clone()),
                        ),
                );
            }
            for row in &section.rows {
                let index = row_ix;
                row_ix += 1;
                let selected = index == view.selected;
                let hover_key = format!("quick-jump:row:{index}");
                let hover = self.hover_value(&hover_key);
                let (icon, icon_color) = target_icon(&row.target, selected, &p, &folders);
                let row_bg = if selected {
                    p.accent_soft
                } else if hover > 0.01 {
                    alpha_mul(p.hover, hover)
                } else {
                    transparent()
                };
                let hover_listener_key = hover_key.clone();
                let target = row.target.clone();
                let row_key = hover_key.clone();
                let detail = row.detail.clone();
                let label = row.label.clone();
                sections = sections.child(
                    h_flex()
                        .id(row_key)
                        .h(px(QUICK_JUMP_ROW_H))
                        .mx(px(6.))
                        .px(px(10.))
                        .gap(px(10.))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(row_bg)
                        .items_center()
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.set_hover_target(&hover_listener_key, if *hovered { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.quick_jump_confirm_target(target.clone(), window, cx);
                            }),
                        )
                        .child(icon_el(icon, metrics::ICON_ROW, icon_color))
                        .child(
                            t_body()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(p.text)
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .whitespace_nowrap()
                                .child(detail),
                        ),
                );
            }
        }

        let body: AnyElement = if query_active && view.rows.is_empty() {
            v_flex()
                .w_full()
                .px(px(20.))
                .py(px(26.))
                .items_center()
                .gap(px(6.))
                .child(icon_el(IconName::Search, metrics::ICON_EMPTY, p.text_tertiary))
                .child(
                    t_body()
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("没有匹配的目的地")),
                )
                .child(
                    t_caption()
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("试试输入拼音首字母，如 lw、jgsj")),
                )
                .into_any_element()
        } else {
            div()
                .id("quick-jump:body")
                .w_full()
                .max_h(px(layout.body_max_h))
                .track_scroll(&scroll)
                .overflow_y_scrollbar()
                .child(sections)
                .into_any_element()
        };

        let footer = h_flex()
            .flex_shrink_0()
            .h(px(QUICK_JUMP_FOOTER_H))
            .px(px(16.))
            .items_center()
            .child(
                t_caption()
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("↑↓ 选择 · Enter 跳转 · Esc 关闭")),
            );

        let shell = floating_surface(&p, RADIUS_DIALOG)
            .id("quick-jump:shell")
            .w(px(layout.width))
            .max_h(px(layout.max_h))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.handle_quick_jump_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(sep(&p))
            .child(body)
            .child(sep(&p))
            .child(footer);

        let scrim = crate::ui::shared::modal_shell::scrim_alpha(p.is_dark);
        let overlay = crate::ui::shared::modal_shell::frame()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.close_quick_jump(window, cx);
                }),
            )
            .child(crate::ui::shared::modal_shell::backdrop(hsla(
                0., 0., 0., scrim,
            )))
            .child(
                crate::ui::shared::modal_shell::top_centered(layout.top).child(shell),
            );
        Some(overlay)
    }
}
