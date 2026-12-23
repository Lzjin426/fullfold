//! 预览层（单图灯箱 / 空格快看 / 内嵌详情）快捷键路由。
//!
//! 从 `keyboard.rs` 拆出以守住单文件体量红线，并统一修复：
//! - 外部仓库预览 `Cmd/Ctrl+C` 只复制主图库条目（绝不错拷同下标条目）；
//! - `Cmd/Ctrl + =/-` 三处入口全部生效；
//! - `1` 键切 1:1 真实像素在快看、详情、单图灯箱全部可用；
//! - 关闭淡出期（`closing == true`）不消费按键，避免误拦截后续操作。

use crate::*;

/// 外部仓库预览绝不错拷主图库条目的守卫。
pub(crate) fn preview_copy_allowed(source: PreviewSource) -> bool {
    source == PreviewSource::Gallery
}

/// 主列表 Query 回包只对齐主图库预览；Quiet/外部仓库详情不参与列表下标重算。
pub(crate) fn preview_list_refresh_applies(source: PreviewSource) -> bool {
    source == PreviewSource::Gallery
}

/// 关闭淡出期不消费按键（避免误拦截后续操作）。
pub(crate) fn preview_should_consume(closing: bool) -> bool {
    !closing
}

/// 正文图片灯箱方向键映射：仅裸 ←/→ 切同篇上一张/下一张，带修饰键不抢键。
pub(crate) fn image_preview_arrow_step(
    key: &str,
    mods: crate::keymap::KeyMods,
) -> Option<isize> {
    if mods.control || mods.platform || mods.alt || mods.shift {
        return None;
    }
    match key {
        "left" => Some(-1),
        "right" => Some(1),
        _ => None,
    }
}

/// 三处入口统一的缩放命令语义：映射自 `keymap` 生效绑定（含自定义改键）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewZoomKey {
    In,
    Out,
    ResetFit,
    Actual,
    ToggleActual,
}

/// 旧版写死键位映射（仅保留给纯函数回归测试；运行时一律走 `keymap` 生效绑定）。
#[cfg(test)]
pub(crate) fn preview_zoom_key(key: &str, cmd: bool) -> Option<PreviewZoomKey> {
    match key {
        "0" if cmd => Some(PreviewZoomKey::ToggleActual),
        "0" => Some(PreviewZoomKey::ResetFit),
        "1" => Some(PreviewZoomKey::Actual),
        "+" | "=" => Some(PreviewZoomKey::In),
        "-" | "_" => Some(PreviewZoomKey::Out),
        _ => None,
    }
}

impl AppView {
    fn preview_zoom_action(&self, key: &str, mods: Modifiers) -> Option<PreviewZoomKey> {
        let spec = self.matched_shortcut(key, mods)?;
        match spec.id {
            "view.zoom_in" | "gallery.zoom_in" => Some(PreviewZoomKey::In),
            "view.zoom_out" | "gallery.zoom_out" => Some(PreviewZoomKey::Out),
            "view.zoom_reset" => Some(PreviewZoomKey::ToggleActual),
            "gallery.actual" => Some(PreviewZoomKey::Actual),
            "gallery.fit" => Some(PreviewZoomKey::ResetFit),
            _ => None,
        }
    }

    fn overlay_copy_target(&self) -> Option<ItemId> {
        if !preview_copy_allowed(self.preview_source()) {
            return None;
        }
        let ov = self.modal.overlay.as_ref()?;
        self.collection.items.get(ov.index).map(|item| item.id.clone())
    }

    /// 单图灯箱与快看/详情统一按键路由；返回 true 表示已消费。
    pub(crate) fn handle_preview_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        cmd: bool,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // 0.85 单图灯箱（阅读器 / 快照）
        if let Some(st) = self.modal.image_preview.as_ref() {
            if !preview_should_consume(st.closing) {
                return false;
            }
            if let Some(step) = image_preview_arrow_step(
                key,
                crate::keymap::KeyMods::from_gpui(mods),
            ) {
                self.image_preview_step(step, cx);
            } else if let Some(action) = self.preview_zoom_action(key, mods) {
                match action {
                    PreviewZoomKey::In => self.image_preview_zoom_step(true),
                    PreviewZoomKey::Out => self.image_preview_zoom_step(false),
                    PreviewZoomKey::ResetFit => self.image_preview_reset_fit(),
                    PreviewZoomKey::Actual => self.image_preview_set_actual(),
                    PreviewZoomKey::ToggleActual => self.image_preview_toggle_actual(),
                }
            } else if key == "escape" {
                self.close_image_preview();
            }
            cx.stop_propagation();
            cx.notify();
            return true;
        }

        // 0.9 快看 / 详情
        let Some(ov) = self.modal.overlay.as_ref() else {
            return false;
        };
        if !preview_should_consume(ov.closing) {
            return false;
        }
        let mode = ov.mode;
        // 空格统一走纯状态机：按住/长按连发吞掉；快看图片再按关闭。
        if key == "space" && matches!(mode, PreviewMode::Detail | PreviewMode::QuickLook) {
            let action = crate::ui::detail_view::space_press_action(
                Some(mode),
                None,
                None,
                self.collection.items.len(),
                ev.is_held,
                self.collection.space_hold_opened_at.is_some(),
            );
            if let crate::ui::detail_view::SpacePress::CloseQuickLook = action {
                self.close_preview();
                self.grid_focus.focus(window, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        match mode {
            PreviewMode::Detail => {
                // iCloud 顶栏下拉菜单是详情之上的顶层浮层：Esc 只收菜单并还焦触发钮；
                // 缩放快捷键关闭菜单后照常生效；其余按键一律停在菜单层，不穿透切图/关详情。
                if self.detail_header_menu().is_some() {
                    if key == "escape" && !ev.is_held && !mods.alt && !mods.shift {
                        let focus = self
                            .modal
                            .overlay
                            .as_ref()
                            .and_then(|ov| ov.detail_header_menu_focus.clone());
                        self.close_detail_header_menu();
                        if let Some(focus) = focus {
                            focus.focus(window, cx);
                        }
                        cx.stop_propagation();
                        cx.notify();
                        return true;
                    }
                    let zoom_shortcut = !cmd && !mods.alt && !mods.shift
                        && [
                            "view.zoom_in",
                            "view.zoom_out",
                            "view.zoom_reset",
                            "gallery.zoom_in",
                            "gallery.zoom_out",
                            "gallery.actual",
                            "gallery.fit",
                        ]
                        .iter()
                        .any(|id| self.shortcut_matches(id, key, mods));
                    if !zoom_shortcut {
                        cx.stop_propagation();
                        cx.notify();
                        return true;
                    }
                    let focus = self
                        .modal
                        .overlay
                        .as_ref()
                        .and_then(|ov| ov.detail_header_menu_focus.clone());
                    self.close_detail_header_menu();
                    if let Some(focus) = focus {
                        focus.focus(window, cx);
                    }
                }
                if let Some(action) = self.preview_zoom_action(key, mods) {
                    match action {
                        PreviewZoomKey::In => self.overlay_zoom_step(true),
                        PreviewZoomKey::Out => self.overlay_zoom_step(false),
                        PreviewZoomKey::ResetFit => self.overlay_reset_fit(),
                        PreviewZoomKey::Actual => self.overlay_set_actual(),
                        PreviewZoomKey::ToggleActual => self.overlay_toggle_actual(),
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return true;
                }
                let matched = self.matched_shortcut(key, mods).map(|s| s.id);
                if matched == Some("item.copy") {
                    if let Some(id) = self.overlay_copy_target() {
                        self.bg.send(Job::CopyItems(vec![id]));
                    }
                } else if matched == Some("item.copy_ai") {
                    self.copy_ai_detail_preview(cx);
                } else if matched == Some("item.trash") {
                    if self.preview_source() == PreviewSource::Gallery {
                        self.delete_current_preview_item(cx);
                    }
                } else if matched == Some("panel.inspector") {
                    self.toggle_inspector();
                } else if matched == Some("shortcuts.open") {
                    self.open_shortcuts(window, cx);
                } else {
                    match key {
                        "escape" => {
                            self.close_preview();
                            self.grid_focus.focus(window, cx);
                        }
                        "left" => {
                            if self.preview_source() != PreviewSource::Gallery
                                || self.preview_neighbor_index(-1).is_some()
                            {
                                self.preview_step(-1, cx);
                            }
                        }
                        "right" => {
                            if self.preview_source() != PreviewSource::Gallery
                                || self.preview_neighbor_index(1).is_some()
                            {
                                self.preview_step(1, cx);
                            }
                        }
                        "f" if !cmd => {
                            // 预留：不再有星标动作，吞掉裸 F 避免落到输入上下文。
                        }
                        _ => {}
                    }
                }
                cx.stop_propagation();
                cx.notify();
                true
            }
            PreviewMode::QuickLook => {
                if let Some(action) = self.preview_zoom_action(key, mods) {
                    match action {
                        PreviewZoomKey::In => self.overlay_zoom_step(true),
                        PreviewZoomKey::Out => self.overlay_zoom_step(false),
                        PreviewZoomKey::ResetFit => self.overlay_reset_fit(),
                        PreviewZoomKey::Actual => self.overlay_set_actual(),
                        PreviewZoomKey::ToggleActual => self.overlay_toggle_actual(),
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return true;
                }
                let matched = self.matched_shortcut(key, mods).map(|s| s.id);
                if matched == Some("item.copy") {
                    if let Some(id) = self.overlay_copy_target() {
                        self.bg.send(Job::CopyItems(vec![id]));
                    }
                } else if matched == Some("item.copy_ai") {
                    self.copy_ai_detail_preview(cx);
                } else if matched == Some("item.trash") {
                    if self.preview_source() == PreviewSource::Gallery {
                        self.delete_current_preview_item(cx);
                    }
                } else if matched == Some("panel.inspector") {
                    self.toggle_inspector();
                } else if matched == Some("shortcuts.open") {
                    self.open_shortcuts(window, cx);
                } else {
                    match key {
                        "escape" => {
                            self.close_preview();
                            self.grid_focus.focus(window, cx);
                        }
                        "left" => self.preview_step(-1, cx),
                        "right" => self.preview_step(1, cx),
                        "enter" | "return" => {
                            if let Some(ix) = self.modal.overlay.as_ref().map(|ov| ov.index) {
                                if self.preview_source() == PreviewSource::Quiet {
                                    self.open_quiet_detail(ix, cx);
                                } else {
                                    self.open_detail(ix, cx);
                                }
                            }
                        }
                        "f" if !cmd => {
                            // 预留：不再有星标动作，吞掉裸 F 避免落到输入上下文。
                        }
                        _ => {}
                    }
                }
                cx.stop_propagation();
                cx.notify();
                true
            }
        }
    }

    /// 图库 / 外部仓库空格快看：优先已选，其次悬停卡片；短按/长按由 key_up 收尾。
    pub(crate) fn handle_gallery_preview_space_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        cmd: bool,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !(self.space == AppSpace::Gallery
            && key == "space"
            && self.modal.overlay.is_none()
            && !cmd
            && !mods.shift
            && !mods.alt)
        {
            return false;
        }
        cx.stop_propagation();
        if !ev.is_held {
            if self.quiet_gallery_active() {
                let selected = self.quiet.selected_flat_index();
                if let crate::ui::detail_view::SpacePress::Open(ix) =
                    crate::ui::detail_view::space_press_action(
                        None,
                        selected,
                        self.quiet.hovered,
                        self.quiet.flat.len(),
                        ev.is_held,
                        self.collection.space_hold_opened_at.is_some(),
                    )
                {
                    self.open_quiet_quicklook(ix, window, cx);
                    cx.notify();
                }
            } else if !matches!(self.navigation.nav, NavSel::QuietRepo(_)) {
                let selected = self
                    .collection
                    .selection
                    .first()
                    .and_then(|id| self.collection.items.iter().position(|item| &item.id == id));
                if let crate::ui::detail_view::SpacePress::Open(ix) =
                    crate::ui::detail_view::space_press_action(
                        None,
                        selected,
                        self.collection.hovered_gallery_item,
                        self.collection.items.len(),
                        ev.is_held,
                        self.collection.space_hold_opened_at.is_some(),
                    )
                {
                    // 外部只读搜索结果不进入内部灯箱：空格不打开内部预览。
                    if self
                        .collection
                        .items
                        .get(ix)
                        .is_some_and(|item| item.origin.is_none())
                    {
                        // 图片与本地视频都可空格快看（视频由预览层独立播放器直接开播）。
                        self.open_quicklook_from_gallery(ix, window, cx);
                        cx.notify();
                    }
                }
            }
        }
        true
    }

    /// 外部仓库（Quiet / Obsidian / 本机文件夹）进入详情：优先选中项，其次悬停项。
    pub(crate) fn quiet_detail_target_index(&self) -> Option<usize> {
        self.quiet
            .selected_flat_index()
            .or(self.quiet.hovered)
            .filter(|ix| *ix < self.quiet.flat.len())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ui_preview_keyboard_tests.rs"]
mod preview_keyboard_tests;
