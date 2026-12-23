//! 文件夹 / 标签图标浮层（方案 A）：288px 紧凑锚定浮层、`[ 图标 | Emoji ]` 分段、
//! 双语实时搜索、8 颗柔和语义色点、42 颗 1.5px 线性图标与高频 Emoji + 自定义输入。

use std::cell::Cell;
use std::rc::Rc;

use super::*;
use crate::api::{IconKind, IconSpec, normalize_icon_spec};
use crate::icon_catalog;
use crate::state::icon_picker::{
    IconPickerTab, IconPickerTarget, color_value_for_index, custom_emoji_feedback,
    estimate_panel_height, folder_color_index, icon_after_color_click, picker_panel_width,
    place_icon_picker,
};
use crate::ui::metrics::icon_picker as m;
use gpui_kit::component::input::InputState;

#[path = "icon_picker_view.rs"]
mod icon_picker_view;

fn search_placeholder_for(tab: IconPickerTab) -> &'static str {
    if tab.is_emoji() {
        crate::i18n::t("搜索 Emoji")
    } else {
        crate::i18n::t("搜索图标")
    }
}

/// 1.5px 线性图标（按实际尺寸换算描边，保证视觉恒定 1.5px）。
fn line_glyph(icon_id: &str, size: f32, color: Hsla) -> AnyElement {
    match icon_catalog::line_svg(icon_id, size) {
        Some(svg) => div()
            .flex_shrink_0()
            .w(px(size))
            .h(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(
                gpui_kit::component::Icon::default()
                    .data(&svg)
                    .text_color(color)
                    .size(px(size)),
            )
            .into_any_element(),
        None => icon_el(IconName::Folder, size, color).into_any_element(),
    }
}

fn sidebar_emoji(value: &str) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_size(px(m::SIDEBAR_EMOJI_SIZE))
        .line_height(relative(1.0))
        .child(value.to_string())
        .into_any_element()
}

/// 侧栏文件夹图标槽内容：自定义线性图标 / Emoji / 默认文件夹图标。
pub(super) fn sidebar_folder_glyph(icon: Option<&IconSpec>, tint: Hsla) -> AnyElement {
    match icon {
        Some(IconSpec {
            kind: IconKind::Line,
            value,
        }) if icon_catalog::is_catalog_line_icon(value) => {
            line_glyph(value, SIDEBAR_ICON_SLOT, tint)
        }
        Some(IconSpec {
            kind: IconKind::Emoji,
            value,
        }) => sidebar_emoji(value),
        _ => icon_el(IconName::Folder, SIDEBAR_ICON_SLOT, tint).into_any_element(),
    }
}

/// 侧栏标签图标槽内容：自定义线性图标 / Emoji / 默认 `#`（仅自定义颜色时着色）。
pub(super) fn sidebar_tag_glyph(
    icon: Option<&IconSpec>,
    color: Option<&str>,
    selected: bool,
    hover: f32,
    p: &crate::palette::Palette,
) -> AnyElement {
    let base = crate::palette::folder_tint(color, "");
    let tint = crate::palette::mix(base, p.text, 0.22 * hover);
    match icon {
        Some(IconSpec {
            kind: IconKind::Line,
            value,
        }) if icon_catalog::is_catalog_line_icon(value) => {
            line_glyph(value, SIDEBAR_ICON_SLOT, tint)
        }
        Some(IconSpec {
            kind: IconKind::Emoji,
            value,
        }) => sidebar_emoji(value),
        _ => {
            let hash_color = if color.is_some() {
                tint
            } else if selected {
                p.text
            } else {
                crate::palette::mix(crate::palette::sidebar_section_text(p), p.text, 0.22 * hover)
            };
            icon_el(IconName::Hash, metrics::ICON_ROW, hash_color).into_any_element()
        }
    }
}

impl AppView {
    /// 目标当前样式：`(icon, color)`。
    fn picker_target_style(&self, target: &IconPickerTarget) -> (Option<IconSpec>, Option<String>) {
        match target {
            IconPickerTarget::Folder(id) => self
                .collection
                .folders
                .iter()
                .find(|f| &f.id == id)
                .map(|f| (f.icon.clone(), f.color.clone()))
                .unwrap_or((None, None)),
            IconPickerTarget::Tag(name) => self
                .collection
                .base_tags
                .iter()
                .chain(self.collection.tags.iter())
                .find(|t| t.name.eq_ignore_ascii_case(name))
                .map(|t| (t.icon.clone(), t.color.clone()))
                .unwrap_or((None, None)),
        }
    }

    fn picker_target_exists(&self, target: &IconPickerTarget) -> bool {
        match target {
            IconPickerTarget::Folder(id) => self.collection.folders.iter().any(|f| &f.id == id),
            IconPickerTarget::Tag(name) => self
                .collection
                .base_tags
                .iter()
                .chain(self.collection.tags.iter())
                .any(|t| t.name.eq_ignore_ascii_case(name)),
        }
    }

    /// 侧栏文件夹行图标槽：左键打开图标浮层（不触发整行筛选）。
    pub(super) fn folder_icon_slot(
        &mut self,
        id: &str,
        icon: Option<&IconSpec>,
        tint: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = format!("nav:folder-icon:{id}");
        let tip_key = key.clone();
        let hover = self.hover_value(&key);
        let key_hover = key.clone();
        let id_owned = id.to_string();
        let glyph_tint = mix(tint, p.text, 0.22 * hover);
        let slot = div()
            .id(key)
            .relative()
            .w(px(SIDEBAR_ICON_HIT))
            .h(px(SIDEBAR_ICON_HIT))
            .ml(px(-SIDEBAR_ICON_HIT_INSET))
            .mr(px(-SIDEBAR_ICON_HIT_INSET))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(alpha_mul(p.accent_soft, hover))
            .cursor_pointer()
            .child(sidebar_folder_glyph(icon, glyph_tint))
            .on_hover(cx.listener({
                let key_hover = key_hover.clone();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key_hover, if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter_with_dwell(
                            "sidebar-icon",
                            &key_hover,
                            crate::hover_intent::ICON_DWELL,
                        );
                    } else {
                        this.tip_leave("sidebar-icon", &key_hover);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.tip_press("sidebar-icon", &key_hover);
                    this.open_icon_picker(IconPickerTarget::Folder(id_owned.clone()), window, cx);
                }),
            )
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
        let slot = with_hairline_border_stateful(slot, alpha_mul(p.accent, hover * 0.38));
        with_icon_tip(
            slot,
            &p,
            self.active_tip(),
            &tip_key,
            TipPlacement::BelowLeft,
            crate::i18n::t("更改图标"),
            None,
        )
    }

    /// 侧栏标签行图标槽：左键打开图标浮层（不触发整行切换标签）。
    pub(super) fn tag_icon_slot(
        &mut self,
        name: &str,
        icon: Option<&IconSpec>,
        color: Option<&str>,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = format!("nav:tag-icon:{name}");
        let tip_key = key.clone();
        let hover = self.hover_value(&key);
        let key_hover = key.clone();
        let name_owned = name.to_string();
        let slot = div()
            .id(key)
            .relative()
            .w(px(SIDEBAR_ICON_HIT))
            .h(px(SIDEBAR_ICON_HIT))
            .ml(px(-SIDEBAR_ICON_HIT_INSET))
            .mr(px(-SIDEBAR_ICON_HIT_INSET))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::palette::RADIUS_PILL))
            .bg(alpha_mul(p.accent_soft, hover))
            .cursor_pointer()
            .child(sidebar_tag_glyph(icon, color, selected, hover, &p))
            .on_hover(cx.listener({
                let key_hover = key_hover.clone();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key_hover, if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter_with_dwell(
                            "sidebar-icon",
                            &key_hover,
                            crate::hover_intent::ICON_DWELL,
                        );
                    } else {
                        this.tip_leave("sidebar-icon", &key_hover);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.tip_press("sidebar-icon", &key_hover);
                    this.open_icon_picker(IconPickerTarget::Tag(name_owned.clone()), window, cx);
                }),
            )
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
        let slot = with_hairline_border_stateful(slot, alpha_mul(p.accent, hover * 0.38));
        with_icon_tip(
            slot,
            &p,
            self.active_tip(),
            &tip_key,
            TipPlacement::BelowLeft,
            crate::i18n::t("更改图标"),
            None,
        )
    }

    /// 打开图标浮层：锚定目标行原地弹出，按当前图标种类决定初始页签。
    pub(crate) fn open_icon_picker(
        &mut self,
        target: IconPickerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        let (icon, _) = self.picker_target_style(&target);
        let tab = if matches!(icon.as_ref().map(|s| s.kind), Some(IconKind::Emoji)) {
            IconPickerTab::Emoji
        } else {
            IconPickerTab::Line
        };
        let placeholder = search_placeholder_for(tab);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let custom = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("输入或粘贴一个 Emoji"))
        });
        let observe_search = cx.observe(&search, |_, _, cx| cx.notify());
        let observe_custom = cx.observe(&custom, |_, _, cx| cx.notify());
        let panel_focus = cx.focus_handle();
        let reduce = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        let mut anim = crate::motion::Tween::new(0.0);
        if reduce {
            anim.jump(1.0);
        } else {
            anim.retarget(
                1.0,
                crate::motion::ANCHOR_MOTION_MS,
                crate::motion::Curve::EaseOut,
                Instant::now(),
            );
        }
        let tab_anim = crate::motion::Tween::new(if tab.is_emoji() { 1.0 } else { 0.0 });
        search.read(cx).focus_handle(cx).focus(window, cx);
        self.navigation.icon_picker = Some(crate::state::icon_picker::IconPickerState {
            target,
            tab,
            search,
            custom,
            panel_focus,
            anim,
            tab_anim,
            ime_esc_consumed: Rc::new(Cell::new(false)),
            ime_enter_consumed: Rc::new(Cell::new(false)),
            _observe_search: observe_search,
            _observe_custom: observe_custom,
        });
        cx.notify();
    }

    /// 关闭图标浮层并归还焦点到侧栏（侧栏不可见时回到主网格）。
    pub(crate) fn close_icon_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.icon_picker.take().is_none() {
            return;
        }
        let collection_visible = self.space != AppSpace::Clips || !self.clip_focus_mode;
        let sidebar_visible = collection_visible && !self.chrome.sidebar_collapsed;
        if sidebar_visible {
            self.sidebar_focus.focus(window, cx);
        } else {
            self.grid_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn apply_picker_tab(
        &mut self,
        tab: IconPickerTab,
        window: &mut Window,
        cx: &mut Context<Self>,
        focus_search: bool,
    ) {
        let (search, changed) = match self.navigation.icon_picker.as_mut() {
            Some(state) => {
                let changed = state.tab != tab;
                state.tab = tab;
                let target = if tab.is_emoji() { 1.0 } else { 0.0 };
                let reduce = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
                if reduce {
                    state.tab_anim.jump(target);
                } else {
                    state.tab_anim.retarget(
                        target,
                        crate::motion::SEG_SLIDE_MS,
                        crate::motion::Curve::EaseOut,
                        Instant::now(),
                    );
                }
                (state.search.clone(), changed)
            }
            None => return,
        };
        if changed {
            let placeholder = search_placeholder_for(tab);
            search.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
        if focus_search {
            search.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn picker_set_tab(
        &mut self,
        tab: IconPickerTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_picker_tab(tab, window, cx, true);
    }

    /// 乐观更新文件夹图标与颜色并落盘；后台回包后由文件夹刷新统一校正。
    pub(crate) fn apply_folder_style(
        &mut self,
        id: &str,
        icon: Option<IconSpec>,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let icon = icon.and_then(|s| normalize_icon_spec(Some(&s)).ok().flatten());
        let color = color.map(|c| c.to_ascii_uppercase());
        if let Some(folder) = self.collection.folders.iter_mut().find(|f| f.id == id) {
            folder.icon = icon.clone();
            folder.color = color.clone();
        }
        self.bg.send(Job::SetFolderStyle {
            id: id.to_string(),
            icon,
            color,
        });
        cx.notify();
    }

    /// 乐观更新标签图标与颜色并落盘。
    pub(crate) fn apply_tag_style(
        &mut self,
        name: &str,
        icon: Option<IconSpec>,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let icon = icon.and_then(|s| normalize_icon_spec(Some(&s)).ok().flatten());
        let color = color.map(|c| c.to_ascii_uppercase());
        for tc in self
            .collection
            .base_tags
            .iter_mut()
            .chain(self.collection.tags.iter_mut())
        {
            if tc.name.eq_ignore_ascii_case(name) {
                tc.icon = icon.clone();
                tc.color = color.clone();
            }
        }
        let scope = self.space.scope();
        self.bg.send(Job::SetTagStyle {
            name: name.to_string(),
            scope,
            icon,
            color,
        });
        cx.notify();
    }

    fn picker_apply_to(
        &mut self,
        target: IconPickerTarget,
        icon: Option<IconSpec>,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match target {
            IconPickerTarget::Folder(id) => self.apply_folder_style(&id, icon, color, cx),
            IconPickerTarget::Tag(name) => self.apply_tag_style(&name, icon, color, cx),
        }
    }

    fn picker_apply_icon(&mut self, icon: Option<IconSpec>, cx: &mut Context<Self>) {
        let Some(target) = self.navigation.icon_picker.as_ref().map(|s| s.target.clone()) else {
            return;
        };
        let (_, color) = self.picker_target_style(&target);
        self.picker_apply_to(target, icon, color, cx);
    }

    pub(crate) fn picker_pick_line(&mut self, icon_id: &str, cx: &mut Context<Self>) {
        if !icon_catalog::is_catalog_line_icon(icon_id) {
            return;
        }
        self.picker_apply_icon(
            Some(IconSpec {
                kind: IconKind::Line,
                value: icon_id.to_string(),
            }),
            cx,
        );
    }

    pub(crate) fn picker_pick_emoji(&mut self, emoji: &str, cx: &mut Context<Self>) {
        let spec = IconSpec {
            kind: IconKind::Emoji,
            value: emoji.to_string(),
        };
        if normalize_icon_spec(Some(&spec)).ok().flatten().is_none() {
            return;
        }
        self.picker_apply_icon(Some(spec), cx);
    }

    /// 点色点：实时着色预览；若当前是 Emoji 则回到默认线性图标（原型行为）。
    pub(crate) fn picker_pick_color(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.navigation.icon_picker.as_ref().map(|s| s.target.clone()) else {
            return;
        };
        let (cur_icon, _) = self.picker_target_style(&target);
        let was_emoji = matches!(cur_icon.as_ref().map(|s| s.kind), Some(IconKind::Emoji));
        let icon = icon_after_color_click(cur_icon.as_ref());
        if was_emoji {
            self.apply_picker_tab(IconPickerTab::Line, window, cx, false);
        }
        self.picker_apply_to(target, icon, color_value_for_index(index), cx);
    }

    /// 恢复默认：图标与颜色一并还原，切回「图标」页签。
    pub(crate) fn picker_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.navigation.icon_picker.as_ref().map(|s| s.target.clone()) else {
            return;
        };
        self.apply_picker_tab(IconPickerTab::Line, window, cx, false);
        self.picker_apply_to(target, None, None, cx);
    }

    /// 提交自定义 Emoji：仅接受单个合法 Emoji（兼容 ZWJ 组合、肤色、旗帜、键帽）。
    pub(crate) fn picker_submit_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(custom) = self.navigation.icon_picker.as_ref().map(|s| s.custom.clone()) else {
            return;
        };
        let raw = custom.read(cx).value().to_string();
        let (valid, _) = custom_emoji_feedback(&raw);
        let Some(value) = valid else {
            cx.notify();
            return;
        };
        self.picker_apply_icon(
            Some(IconSpec {
                kind: IconKind::Emoji,
                value,
            }),
            cx,
        );
        custom.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    /// Tab / Shift+Tab 在浮层内循环：不逃逸到背景。
    pub(crate) fn cycle_icon_picker_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        backwards: bool,
    ) {
        let Some(state) = self.navigation.icon_picker.as_ref() else {
            return;
        };
        let panel = state.panel_focus.clone();
        let search = state.search.read(cx).focus_handle(cx);
        let custom = state.custom.read(cx).focus_handle(cx);
        let emoji = state.tab.is_emoji();
        if backwards {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        if !panel.contains_focused(window, cx) {
            if backwards && emoji {
                custom.focus(window, cx);
            } else {
                search.focus(window, cx);
            }
        }
        cx.notify();
    }

    /// 浮层打开时的键盘收口：Esc 收起并还焦；Enter 提交自定义 Emoji；其余键不穿透后台。
    pub(crate) fn handle_icon_picker_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.navigation.icon_picker.as_ref() else {
            return;
        };
        let composing = state.search.read(cx).is_composing() || state.custom.read(cx).is_composing();
        let ime_esc = if key == "escape" {
            state.ime_esc_consumed.replace(false)
        } else {
            false
        };
        let ime_enter = if matches!(key, "enter" | "return") {
            state.ime_enter_consumed.replace(false)
        } else {
            false
        };
        if composing || ime_esc || ime_enter {
            return;
        }
        let cmd = mods.control || mods.platform || mods.alt;
        if key == "escape" && !mods.shift {
            self.close_icon_picker(window, cx);
            return;
        }
        if matches!(key, "enter" | "return")
            && !cmd
            && !mods.shift
            && !ev.is_held
            && state.tab.is_emoji()
            && state.custom.read(cx).focus_handle(cx).is_focused(window)
        {
            self.picker_submit_custom(window, cx);
        }
    }
}
