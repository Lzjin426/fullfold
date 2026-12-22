//! 触发钮、实测定位及按键归属。菜单作为按钮的同级元素，不会把菜单点击冒泡成再次开关。
use super::apple_header_layout::AppleHeaderLayout;
use super::apple_timeline::{GridMove, grid_neighbor};
use super::*;
use crate::app::key_scope::{
    KeyScope, OverlayKeyAction, OverlayKind, TextEntryOwner, overlay_key_action,
};
use crate::keymap::KeyMods;
use crate::overlay_pos::{self, Rect, Side};
use crate::state::quiet::ApplePhotosState;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HeaderMenu {
    Date,
    Filter,
    More,
}

impl HeaderMenu {
    fn owns_keyboard(self, scope: KeyScope) -> bool {
        match self {
            Self::Date => scope == KeyScope::TextEntry(TextEntryOwner::AppleDate),
            Self::Filter | Self::More => scope == KeyScope::Overlay(OverlayKind::AppleMenu),
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Date => "apple:date-menu",
            Self::Filter => "apple:filter-menu",
            Self::More => "apple:more",
        }
    }
}

pub(super) struct HeaderFocus {
    triggers: [FocusHandle; 3],
}

impl HeaderFocus {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            triggers: std::array::from_fn(|_| cx.focus_handle()),
        }
    }
    pub(super) fn handle(&self, menu: HeaderMenu) -> FocusHandle {
        self.triggers[menu as usize].clone()
    }
}

pub(crate) struct MenuKeys {
    pub rows: Vec<(FocusHandle, usize)>,
    pub scroll: ScrollHandle,
    pub grid: Option<MenuGrid>,
}

/// 等宽网格（月份 4×3 / 年份 4 列）在菜单焦点行中的位置，供方向键二维移动。
pub(crate) struct MenuGrid {
    /// (焦点句柄, 网格位置下标)。
    pub cells: Vec<(FocusHandle, usize)>,
    pub len: usize,
    pub cols: usize,
}

fn header_menu_position(
    bounds: Bounds<Pixels>,
    panel_size: Size<Pixels>,
    viewport: Size<Pixels>,
) -> overlay_pos::Placed {
    let button = Rect::new(
        bounds.left().as_f32(),
        bounds.top().as_f32(),
        bounds.size.width.as_f32(),
        bounds.size.height.as_f32(),
    );
    overlay_pos::place(
        button,
        (panel_size.width.as_f32(), panel_size.height.as_f32()),
        Rect::new(0., 0., viewport.width.as_f32(), viewport.height.as_f32()),
        Side::Bottom,
    )
}

fn anchored_menu(mut panel: AnyElement) -> Deferred {
    // 延迟到顶栏及内容区完成布局之后。canvas 铺满真实触发器，本帧直接取尺寸，无上帧缓存。
    deferred(
        canvas(
            move |bounds, window, cx| {
                let size = panel.layout_as_root(
                    size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                    window,
                    cx,
                );
                let pos = header_menu_position(bounds, size, window.viewport_size());
                panel.prepaint_at(point(px(pos.x), px(pos.y)), window, cx);
                panel
            },
            |_, mut panel, window, cx| panel.paint(window, cx),
        )
        .absolute()
        .inset_0(),
    )
}

pub(super) fn month_label(year: i32, month: u32, compact: bool) -> String {
    if compact || crate::i18n::lang() == crate::i18n::Lang::En {
        format!("{year}.{month:02}")
    } else {
        crate::i18n::tf(
            "{year}年 {month}月",
            &[("year", year.to_string()), ("month", month.to_string())],
        )
    }
}

impl ApplePhotosState {
    pub(super) fn active_header_menu(&self, layout: AppleHeaderLayout) -> Option<HeaderMenu> {
        if self.date_jump_open {
            Some(HeaderMenu::Date)
        } else if self.filter_menu_open && !layout.merge_filter {
            Some(HeaderMenu::Filter)
        } else if self.any_header_menu_open() {
            Some(HeaderMenu::More)
        } else {
            None
        }
    }

    pub(super) fn toggle_header_menu(&mut self, kind: HeaderMenu, layout: AppleHeaderLayout) {
        let closing = self.active_header_menu(layout) == Some(kind);
        self.close_header_menus();
        if !closing {
            match kind {
                HeaderMenu::Date => self.date_jump_open = true,
                HeaderMenu::Filter => self.filter_menu_open = true,
                HeaderMenu::More => self.arrange_menu_open = true,
            }
        }
    }
}

impl AppView {
    fn apple_date_trigger_label(&self, compact: bool) -> String {
        let apple = &self.quiet.apple;
        if let Some((y, m)) = apple.scope_month {
            return month_label(y, m, compact);
        }
        let anchor = self.apple_header_anchor_ymd();
        if let Some(y) = apple.scope_year.or(anchor
            .filter(|_| apple.date_mode == AppleDateMode::Year)
            .map(|d| d.0))
        {
            return crate::i18n::tf("{year}年", &[("year", y.to_string())]);
        }
        anchor
            .map(|(y, m, _)| month_label(y, m, compact))
            .unwrap_or_else(|| crate::i18n::t("全部日期").into())
    }

    pub(super) fn apple_menu_trigger(
        &mut self,
        kind: HeaderMenu,
        layout: AppleHeaderLayout,
        focus: &Entity<HeaderFocus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = kind.key();
        let active = self.quiet.apple.active_header_menu(layout) == Some(kind);
        let trigger = focus.read(cx).handle(kind);
        let hover = self.hover_value(key);
        let dot = self.apple_header_any_filter();
        let mut button = match kind {
            HeaderMenu::Date => {
                let mut date = h_flex()
                    .id(key)
                    .items_center()
                    .justify_center()
                    .gap(px(metrics::SPACE_4))
                    .h(px(metrics::CONTROL_TALL))
                    .w(px(layout.date_w))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(crate::palette::alpha_mul(
                        p.hover,
                        if active { 1. } else { hover },
                    ))
                    .text_color(p.text)
                    .text_size(px(metrics::ICON_ROW))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer();
                if layout.date_w < metrics::SPACE_32 * 2. {
                    date = date.child(icon_el(IconName::Calendar, metrics::ICON_TOOLBAR, p.text));
                } else {
                    date = date
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(self.apple_date_trigger_label(layout.short_date)),
                        )
                        .child(icon_el(
                            IconName::ChevronDown,
                            metrics::ICON_INLINE,
                            p.text_secondary,
                        ));
                }
                date
            }
            HeaderMenu::Filter => {
                let button = self.pill_inner_btn(key, IconName::Funnel, active, true, dot);
                if layout.narrow {
                    button.w(px(metrics::TOOLBAR_PILL_SINGLE_BTN_W))
                } else {
                    button
                        .w(px(
                            2. * metrics::TOOLBAR_PILL_BTN_W + metrics::TOOLBAR_PILL_GAP
                        ))
                        .gap(px(metrics::SPACE_4))
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text)
                        .child(crate::i18n::t("筛选"))
                }
            }
            HeaderMenu::More => self.pill_inner_btn(
                key,
                IconName::Ellipsis,
                active,
                true,
                layout.merge_filter && dot,
            ),
        };
        let tipped = kind == HeaderMenu::More || (kind == HeaderMenu::Filter && layout.narrow);
        if tipped && !active {
            button = with_icon_tip(
                button,
                &p,
                self.active_tip(),
                key,
                TipPlacement::BelowRight,
                crate::i18n::t(if kind == HeaderMenu::More {
                    "更多"
                } else {
                    "筛选"
                }),
                None,
            );
        }
        let handle = trigger.clone();
        let button = button
            .track_focus(&trigger)
            .focus_visible(|s| s.bg(p.accent_soft))
            .on_key_down(|ev, _, cx| {
                // 触发器还焦后，原生激活键不能同时预览后台图片。
                if matches!(ev.keystroke.key.as_str(), "space" | "enter" | "return") {
                    cx.stop_propagation();
                }
            })
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                if tipped {
                    if *h {
                        this.tip_enter("toolbar", key);
                    } else {
                        this.tip_leave("toolbar", key);
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("toolbar", key);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.quiet.apple.toggle_header_menu(kind, layout);
                handle.focus(window, cx);
                if this.quiet.apple.date_jump_open {
                    this.reset_apple_date_picker_view();
                    this.ensure_apple_date_inputs(window, cx);
                }
                cx.notify();
            }));
        let mut wrap = div()
            .id(format!("{}:anchor", key))
            .relative()
            .flex_shrink_0()
            .child(button);
        if active {
            let (panel, keys) = self.build_apple_menu(kind, layout, trigger.clone(), window, cx);
            wrap = wrap
                .child(anchored_menu(panel))
                .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    if !kind.owns_keyboard(this.key_scope()) {
                        return;
                    }
                    let key = ev.keystroke.key.as_str();
                    let mods = KeyMods::from_gpui(ev.keystroke.modifiers);
                    let composing = this.any_input_composing(cx);
                    let action = overlay_key_action(key, mods, ev.is_held, composing);
                    if action == OverlayKeyAction::Close {
                        this.close_apple_menus();
                        trigger.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    let apple = &this.quiet.apple;
                    let editing = kind == HeaderMenu::Date
                        && [&apple.date_from_input, &apple.date_to_input]
                            .into_iter()
                            .flatten()
                            .any(|ent| ent.read(cx).focus_handle(cx).is_focused(window));
                    let tab =
                        key == "tab" && !mods.platform && !mods.control && !mods.alt && !composing;
                    if editing && !tab {
                        return;
                    }
                    // 4 列月份/年份网格：方向键按二维几何移动，越界或无素材格吞键留在原格。
                    if !tab
                        && action == OverlayKeyAction::MenuNavigate
                        && let Some(grid) = keys.grid.as_ref()
                        && let Some(mv) = GridMove::from_key(key)
                        && let Some(&(_, pos)) = grid.cells.iter().find(|(h, _)| h.is_focused(window))
                    {
                        if let Some(target) = grid_neighbor(pos, grid.len, grid.cols, mv)
                            && let Some((handle, _)) =
                                grid.cells.iter().find(|(_, p)| *p == target)
                        {
                            handle.focus(window, cx);
                            keys.scroll.scroll_to_item(1);
                            cx.notify();
                        }
                        cx.stop_propagation();
                        return;
                    }
                    if tab || action == OverlayKeyAction::MenuNavigate {
                        let prev = matches!(key, "up" | "left") || (tab && mods.shift);
                        let current = keys.rows.iter().position(|(h, _)| h.is_focused(window));
                        let n = keys.rows.len();
                        let next = if prev {
                            (current.unwrap_or(0) + n - 1) % n
                        } else {
                            current.map_or(0, |i| (i + 1) % n)
                        };
                        let (handle, index) = &keys.rows[next];
                        handle.focus(window, cx);
                        keys.scroll.scroll_to_item(*index);
                        cx.stop_propagation();
                        cx.notify();
                    } else if action == OverlayKeyAction::Swallow {
                        cx.stop_propagation();
                    }
                }));
        }
        wrap
    }
}

#[cfg(test)]
mod tests {
    use super::HeaderMenu;
    use crate::app::key_scope::{
        HistoryOp, HistoryRoute, ReadOnlySource, ScopeInputs, history_route, matched_command_in,
    };
    use crate::keymap::KeyMods;

    #[test]
    fn date_menu_uses_current_button_bounds_across_header_breakpoints() {
        use super::super::apple_header_layout::plan_apple_header;
        use super::{Side, header_menu_position, overlay_pos};
        use gpui_kit::{Bounds, point, px, size};

        let viewport = size(px(1280.), px(800.));
        let panel = size(px(336.), px(410.));
        for width in [1200., 760., 759., 360., 331., 240., 180.] {
            let layout = plan_apple_header(width, 32., true);
            let mut last_x = None;
            for x in [240., 315.] {
                let button = Bounds::new(point(px(x), px(9.)), size(px(layout.date_w), px(32.)));
                let placed = header_menu_position(button, panel, viewport);
                assert_eq!(placed.side, Side::Bottom);
                assert_eq!(placed.y, 41. + overlay_pos::TRIGGER_GAP);
                assert_eq!(placed.x + 168., x + layout.date_w / 2.);
                if let Some(prev) = last_x {
                    assert_eq!(placed.x - prev, 75.);
                }
                last_x = Some(placed.x);
            }
        }
    }

    #[test]
    fn header_keyboard_is_local_even_without_grid_focus() {
        for menu in [HeaderMenu::Date, HeaderMenu::Filter, HeaderMenu::More] {
            let inputs = ScopeInputs {
                apple_date_jump: menu == HeaderMenu::Date,
                apple_menu_open: menu != HeaderMenu::Date,
                readonly: Some(ReadOnlySource::ApplePhotos),
                ..Default::default()
            };
            let scope = inputs.resolve();
            assert!(menu.owns_keyboard(scope));
            assert!(
                !menu.owns_keyboard(
                    ScopeInputs {
                        dialog_open: true,
                        ..inputs
                    }
                    .resolve()
                )
            );
            assert!(
                !menu.owns_keyboard(
                    ScopeInputs {
                        settings_open: true,
                        ..inputs
                    }
                    .resolve()
                )
            );
            for op in [HistoryOp::Undo, HistoryOp::Redo] {
                assert_eq!(history_route(scope, op), HistoryRoute::Consume);
            }
            for mac in [false, true] {
                for key in [
                    "z",
                    "v",
                    "a",
                    "backspace",
                    "delete",
                    "space",
                    "down",
                    "enter",
                ] {
                    for mods in [
                        KeyMods::default(),
                        KeyMods {
                            platform: mac,
                            control: !mac,
                            ..Default::default()
                        },
                    ] {
                        assert!(
                            matched_command_in(scope, key, mods, mac, &Default::default())
                                .is_none()
                        );
                    }
                }
            }
        }
    }
}
