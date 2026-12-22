//! ⌘J 全局快捷跳转的 AppView 接线：打开 / 关闭 / 键盘裁决 / 目的地落地与最近去过持久化。

use crate::keymap::{self, Chord, KeyMods};
use crate::state::quick_jump::{
    JumpCatalog, JumpRepo, JumpSources, JumpTarget, QuickJumpController, QuickJumpRecents,
    resolve_jump_view,
};
use crate::ui::quick_jump::{QuickJumpOverlay, quick_jump_layout};
use crate::*;

/// 全局快捷跳转快捷键判定结果（纯逻辑，供捕获层与回归测试共用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuickJumpShortcut {
    Open,
    Close,
    Ignore,
}

/// ⌘J 作用域裁决：文本输入 / 阻塞模态 / 顶层浮层不误抢；已打开时再按一次关闭；
/// IME 组字期间不抢开；主窗口、阅读器、预览与只读图库均响应。
pub(crate) fn quick_jump_shortcut_action(
    chord: &Chord,
    key: &str,
    mods: KeyMods,
    mac: bool,
    overlay_open: bool,
    composing: bool,
    scope: crate::app::key_scope::KeyScope,
) -> QuickJumpShortcut {
    if !chord.matches(key, mods, mac) {
        return QuickJumpShortcut::Ignore;
    }
    if overlay_open {
        return QuickJumpShortcut::Close;
    }
    if composing {
        return QuickJumpShortcut::Ignore;
    }
    match scope {
        crate::app::key_scope::KeyScope::TextEntry(_)
        | crate::app::key_scope::KeyScope::Blocked(_)
        | crate::app::key_scope::KeyScope::Overlay(_) => QuickJumpShortcut::Ignore,
        _ => QuickJumpShortcut::Open,
    }
}

fn default_quick_jump_chord() -> Chord {
    Chord::parse("mod+j").expect("默认 ⌘J 和弦合法")
}

impl AppView {
    fn quick_jump_library_key(&self) -> String {
        self.lib
            .as_ref()
            .map(|lib| lib.root.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn build_quick_jump_catalog(&self) -> JumpCatalog {
        let mut tags: Vec<String> = self
            .collection
            .tags
            .iter()
            .map(|tag| tag.name.clone())
            .collect();
        if tags.is_empty() {
            tags = self
                .collection
                .base_tags
                .iter()
                .map(|tag| tag.name.clone())
                .collect();
        }
        let repos: Vec<JumpRepo> = self
            .quiet
            .repos
            .iter()
            .map(|repo| {
                let label = crate::ui::quiet_gallery_view::quiet_repo_display_name(repo);
                let mut aliases = Vec::new();
                match repo.kind {
                    fullfold_core::config::settings::ExternalRepoKind::Quiet => {
                        aliases.push("Quiet".to_string());
                        if repo.name != label {
                            aliases.push(repo.name.clone());
                        }
                    }
                    fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                        aliases.push("Obsidian".to_string());
                        if repo.name != label {
                            aliases.push(repo.name.clone());
                        }
                    }
                    fullfold_core::config::settings::ExternalRepoKind::Folder => {
                        aliases.push("Folder".to_string());
                        aliases.push("本机文件夹".to_string());
                    }
                    fullfold_core::config::settings::ExternalRepoKind::Eagle => {
                        aliases.push("Eagle".to_string());
                    }
                    fullfold_core::config::settings::ExternalRepoKind::ApplePhotos => {
                        aliases.push("iCloud".to_string());
                        aliases.push("Photos".to_string());
                        if repo.name != label {
                            aliases.push(repo.name.clone());
                        }
                    }
                }
                JumpRepo {
                    id: repo.id.clone(),
                    label,
                    aliases,
                }
            })
            .collect();
        JumpCatalog::build(&JumpSources {
            folders: &self.collection.folders,
            tags: &tags,
            repos: &repos,
        })
    }

    pub(crate) fn save_quick_jump_recents(&self) {
        #[cfg(not(target_family = "wasm"))]
        {
            if self.is_fake {
                return;
            }
            if let Some(dir) = crate::settings::config_dir() {
                let path = QuickJumpRecents::path_in(&dir);
                let _ = self.navigation.quick_jump_recents.save_to_path(&path);
            }
        }
    }

    /// 打开 ⌘J 浮层：按当前图库内存状态重建目的地目录并裁剪失效的最近去过。
    pub(crate) fn open_quick_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.quick_jump.is_some() || self.video.close_guard_open {
            return;
        }
        let catalog = self.build_quick_jump_catalog();
        let library_key = self.quick_jump_library_key();
        if !library_key.is_empty() {
            let pruned = self
                .navigation
                .quick_jump_recents
                .prune(&library_key, |key| catalog.contains_key(key));
            if pruned {
                self.save_quick_jump_recents();
            }
        }
        let recent_keys = self.navigation.quick_jump_recents.keys(&library_key).to_vec();
        let controller = QuickJumpController::new(catalog, recent_keys);
        let placeholder = crate::i18n::t("搜索文件夹、标签或视图…");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let input_for_sub = input.clone();
        let sub = cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, _, cx| {
            if !matches!(ev, InputEvent::Change) {
                return;
            }
            let next = input_for_sub.read(cx).value().to_string();
            let Some(overlay) = this.navigation.quick_jump.as_mut() else {
                return;
            };
            if overlay.controller.set_query(&next) {
                overlay.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        let return_focus = window.focused(cx);
        let input_focus = input.read(cx).focus_handle(cx);
        self.navigation.quick_jump = Some(QuickJumpOverlay {
            input,
            controller,
            return_focus,
            scroll: gpui_kit::ScrollHandle::new(),
            _sub: sub,
        });
        input_focus.focus(window, cx);
        cx.notify();
    }

    /// 关闭 ⌘J 浮层并归还打开前的焦点（缺失时回落到主网格）。
    pub(crate) fn close_quick_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = self.navigation.quick_jump.take() else {
            return;
        };
        let target = overlay
            .return_focus
            .unwrap_or_else(|| self.grid_focus.clone());
        target.focus(window, cx);
        cx.notify();
    }

    /// 窗口根捕获阶段的 ⌘J：不依赖子控件焦点，与 ⌘K 同样全局响应。
    pub(crate) fn handle_quick_jump_capture(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let chord = keymap::effective_chord_with(
            "quick_jump.open",
            &self.settings.shortcut_overrides,
        )
        .unwrap_or_else(default_quick_jump_chord);
        let mods = KeyMods::from_gpui(ev.keystroke.modifiers);
        let action = quick_jump_shortcut_action(
            &chord,
            ev.keystroke.key.as_str(),
            mods,
            crate::platform::caps().is_macos,
            self.navigation.quick_jump.is_some(),
            self.any_input_composing(cx),
            self.key_scope(),
        );
        match action {
            QuickJumpShortcut::Open => {
                self.open_quick_jump(window, cx);
                cx.notify();
                true
            }
            QuickJumpShortcut::Close => {
                self.close_quick_jump(window, cx);
                cx.notify();
                true
            }
            QuickJumpShortcut::Ignore => false,
        }
    }

    /// ⌘J 浮层按键裁决：↑/↓ 移动、Enter 确认、Esc 关闭；输入字符留给输入框。
    pub(crate) fn handle_quick_jump_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(overlay) = self.navigation.quick_jump.as_ref() else {
            return false;
        };
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let modified = mods.shift || mods.control || mods.platform || mods.alt;
        let composing = overlay.input.read(cx).is_composing();
        if key == "escape" {
            if !modified && !composing && !ev.is_held {
                self.close_quick_jump(window, cx);
            }
            return true;
        }
        if matches!(key, "enter" | "return") {
            if !modified && !composing && !ev.is_held {
                self.quick_jump_confirm(window, cx);
            }
            return true;
        }
        if matches!(key, "up" | "down") {
            if !modified && !composing {
                let delta = if key == "up" { -1 } else { 1 };
                let layout = quick_jump_layout(self.viewport_w, self.viewport_h);
                let body_h = layout.body_max_h;
                if let Some(overlay) = self.navigation.quick_jump.as_mut() {
                    overlay.controller.move_selection(delta);
                    let selected = overlay.controller.view().selected;
                    let y = overlay.controller.row_offset_y(selected);
                    let scroll = overlay.scroll.clone();
                    let current = (-scroll.offset().y.as_f32()).max(0.0);
                    let mut target = current;
                    if y < current {
                        target = y;
                    } else if y + crate::state::quick_jump::QUICK_JUMP_ROW_H > current + body_h {
                        target = y + crate::state::quick_jump::QUICK_JUMP_ROW_H - body_h;
                    }
                    scroll.set_offset(point(px(0.), px(-target.max(0.0))));
                }
            }
            return true;
        }
        if key == "tab" {
            return true;
        }
        false
    }

    pub(crate) fn quick_jump_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self
            .navigation
            .quick_jump
            .as_ref()
            .and_then(|overlay| overlay.controller.confirm())
        else {
            return;
        };
        self.quick_jump_confirm_target(target, window, cx);
    }

    pub(crate) fn quick_jump_confirm_target(
        &mut self,
        target: JumpTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_quick_jump(window, cx);
        if !self.apply_quick_jump_target(&target, window, cx) {
            return;
        }
        let library_key = self.quick_jump_library_key();
        if !library_key.is_empty()
            && self
                .navigation
                .quick_jump_recents
                .record(&library_key, &target.record_key())
        {
            self.save_quick_jump_recents();
        }
        cx.notify();
    }

    /// 落地一个目的地：只切空间 / 导航 / 筛选，不修改任何选中条目或图库数据。
    fn apply_quick_jump_target(
        &mut self,
        target: &JumpTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(resolution) = resolve_jump_view(
            target,
            self.space,
            &self.navigation.conds,
            &self.collection.folders,
        ) else {
            return false;
        };
        if resolution.space != self.space {
            self.set_space(resolution.space, window, cx);
        }
        match target {
            JumpTarget::Inbox => self.set_nav(NavSel::Inbox, window, cx),
            JumpTarget::All => self.set_nav(NavSel::All, window, cx),
            JumpTarget::Archived => self.set_nav(NavSel::Archived, window, cx),
            JumpTarget::Folder(id) => {
                self.set_nav(NavSel::Folder(id.clone()), window, cx);
            }
            JumpTarget::Tag(name) => {
                // 目的地标签必须激活而不是把已选标签反向关掉。
                self.navigation.conds = Conditions::default();
                self.set_nav(NavSel::Tag(name.clone()), window, cx);
            }
            JumpTarget::Repo(id) => self.set_nav(NavSel::QuietRepo(id.clone()), window, cx),
            JumpTarget::Space(_) => {}
        }
        true
    }
}
