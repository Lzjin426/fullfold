//! 阅读器作用域按键路由与文章标注撤回入口。
//!
//! 纯净阅读与网页快照共用同一份当前文章标注历史：Cmd+Z / Cmd+Shift+Z 只作用于
//! 当前文章标注，绝不触碰全局图库撤回栈；方向键/翻页键滚动正文而非切换条目。

use std::collections::BTreeMap;

use crate::app::key_scope::{self, KeyScope};
use crate::keymap::KeyMods;
use crate::ui::reader_pane::ReaderViewMode;
use crate::*;

/// 阅读器内单个按键的纯裁决结果（真实分发与回归测试共用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReaderAction {
    Undo,
    Redo,
    SelectAll,
    Copy,
    ClearSelection,
    ScrollUp { page: bool, home: bool },
    ScrollDown { page: bool, end: bool },
    Dispatch(&'static str),
    Escape,
    Consume,
}

fn is_delete_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "backspace" | "delete" | "del"
    )
}

/// 阅读器作用域按键裁决：只返回当前文章/正文动作，禁止任何图库写命令与全局撤回。
pub(crate) fn reader_action_for_key(
    key: &str,
    mods: KeyMods,
    mac: bool,
    overrides: &BTreeMap<String, String>,
) -> ReaderAction {
    let cmd = mods.control || mods.platform;
    if key == "escape" && !cmd && !mods.alt && !mods.shift {
        return ReaderAction::Escape;
    }
    // Backspace / Delete 在阅读器内只清选区/忽略，绝不删除文章或后台多选条目。
    if is_delete_key(key) {
        return if !cmd && !mods.alt && !mods.shift {
            ReaderAction::ClearSelection
        } else {
            ReaderAction::Consume
        };
    }
    if let Some(spec) = key_scope::matched_command_in(KeyScope::Reader, key, mods, mac, overrides)
    {
        return match spec.id {
            "item.undo" => ReaderAction::Undo,
            "item.redo" | "item.redo_y" => ReaderAction::Redo,
            "item.select_all" => ReaderAction::SelectAll,
            "item.copy" => ReaderAction::Copy,
            "nav.prev" | "nav.prev_list" => ReaderAction::ScrollUp {
                page: false,
                home: false,
            },
            "nav.next" | "nav.next_list" => ReaderAction::ScrollDown {
                page: false,
                end: false,
            },
            "list.page_up" => ReaderAction::ScrollUp {
                page: true,
                home: false,
            },
            "list.page_down" => ReaderAction::ScrollDown {
                page: true,
                end: false,
            },
            "list.home" => ReaderAction::ScrollUp {
                page: false,
                home: true,
            },
            "list.end" => ReaderAction::ScrollDown {
                page: false,
                end: true,
            },
            "gallery.quicklook" => ReaderAction::ScrollDown {
                page: true,
                end: false,
            },
            "gallery.back" => ReaderAction::Escape,
            "gallery.detail" => ReaderAction::Consume,
            id if key_scope::command_allowed_in(KeyScope::Reader, spec) => {
                ReaderAction::Dispatch(id)
            }
            _ => ReaderAction::Consume,
        };
    }
    if !cmd && !mods.alt && !mods.shift {
        match key.to_ascii_lowercase().as_str() {
            "up" | "left" | "k" => {
                return ReaderAction::ScrollUp {
                    page: false,
                    home: false,
                };
            }
            "down" | "right" | "j" => {
                return ReaderAction::ScrollDown {
                    page: false,
                    end: false,
                };
            }
            "pageup" => {
                return ReaderAction::ScrollUp {
                    page: true,
                    home: false,
                };
            }
            "pagedown" | "space" => {
                return ReaderAction::ScrollDown {
                    page: true,
                    end: false,
                };
            }
            "home" => {
                return ReaderAction::ScrollUp {
                    page: false,
                    home: true,
                };
            }
            "end" => {
                return ReaderAction::ScrollDown {
                    page: false,
                    end: true,
                };
            }
            _ => {}
        }
    }
    ReaderAction::Consume
}

impl AppView {
    /// 阅读器作用域统一按键入口：阅读器内所有按键在此结案，绝不回落图库主视图。
    pub(crate) fn handle_reader_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        cmd: bool,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 划词轻译气泡与翻译菜单优先于其他阅读器浮层响应 Esc。
        if key == "escape" && !ev.is_held && !cmd && !mods.alt {
            if self.translation.sel.open {
                self.translation_close_selection(window, cx);
                return;
            }
            if self.translation.reader.menu_open {
                self.translation_close_menu(cx);
                self.grid_focus.focus(window, cx);
                return;
            }
        }
        // 阅读器子浮层（归档确认 / 排版 / 底栏文件夹 / 快照配图菜单）：只留 Esc 关闭。
        let sub_overlay = self.clip_reader.as_ref().map(|clip| {
            (
                clip.archive_confirm_open,
                clip.typography_open,
                clip.bottom_folder_open || clip.bottom_tags_expanded,
            )
        });
        if let Some((archive, typography, bottom_folder)) = sub_overlay {
            if archive || typography || bottom_folder {
                if key == "escape" && !ev.is_held && !cmd && !mods.alt {
                    if let Some(clip) = &mut self.clip_reader {
                        if clip.archive_confirm_open {
                            clip.archive_confirm_open = false;
                        } else if clip.typography_open {
                            clip.typography_open = false;
                        } else if clip.bottom_folder_open || clip.bottom_tags_expanded {
                            clip.bottom_tags_expanded = false;
                            clip.bottom_folder_open = false;
                        }
                    }
                    cx.notify();
                }
                return;
            }
        }
        if self.image_adopt_flow.snapshot_menu.is_some() {
            if key == "escape" && !ev.is_held && !cmd && !mods.alt {
                self.close_snapshot_image_menu(cx);
            }
            return;
        }
        let action = reader_action_for_key(
            key,
            KeyMods::from_gpui(mods),
            crate::platform::caps().is_macos,
            &self.settings.shortcut_overrides,
        );
        match action {
            ReaderAction::Undo => {
                let _ = self.undo_highlight_change(cx);
            }
            ReaderAction::Redo => {
                let _ = self.redo_highlight_change(cx);
            }
            ReaderAction::SelectAll => self.select_reader_body_all(cx),
            ReaderAction::Copy => {
                let _ = self.clip_reader_copy(cx);
            }
            ReaderAction::ClearSelection => {
                self.close_annotation_popover(cx);
            }
            ReaderAction::ScrollUp {
                page,
                home,
            } => self.scroll_reader_body(true, page, home.then_some(false), cx),
            ReaderAction::ScrollDown {
                page,
                end,
            } => self.scroll_reader_body(false, page, end.then_some(true), cx),
            ReaderAction::Dispatch(id) => {
                if self.dispatch_shortcut_command(id, window, cx) {
                    cx.notify();
                }
            }
            ReaderAction::Escape => {
                self.reader_escape_chain(window, cx);
            }
            ReaderAction::Consume => {}
        }
    }

    /// Cmd+A 只全选当前正文（纯净阅读）；快照页由其 WebView 自行处理，绝不改后台选区。
    pub(crate) fn select_reader_body_all(&mut self, cx: &mut Context<Self>) {
        let tv = self.clip_reader.as_ref().and_then(|clip| {
            (clip.view_mode == ReaderViewMode::Clean)
                .then(|| clip.tv_state.clone())
                .flatten()
        });
        if let Some(tv) = tv {
            tv.update(cx, |state, cx| state.select_all(cx));
        }
        cx.notify();
    }

    /// 方向键 / 翻页 / 空格只滚动当前文章正文，不滚动后台列表、不切换文章。
    fn scroll_reader_body(
        &mut self,
        up: bool,
        page: bool,
        edge: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let snapshot_mode = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.view_mode == ReaderViewMode::Snapshot);
        if snapshot_mode {
            match edge {
                Some(true) => self.snapshot_webview.scroll_to_fraction(1.0),
                Some(false) => self.snapshot_webview.scroll_to_fraction(0.0),
                None => {
                    let step = if page { 600.0 } else { 72.0 };
                    let delta = if up { -step } else { step };
                    self.snapshot_webview.scroll_by_px(delta);
                }
            }
            cx.notify();
            return;
        }
        let Some(tv) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.tv_state.clone())
        else {
            return;
        };
        match edge {
            Some(true) => tv.read(cx).list_state().scroll_to_end(),
            Some(false) => tv.read(cx).list_state().scroll_by(px(-1_000_000.)),
            None => {
                let viewport = tv.read(cx).bounds().size.height.as_f32().max(120.0);
                let step = if page { viewport * 0.85 } else { 64.0 };
                let delta = if up { -step } else { step };
                tv.read(cx).list_state().scroll_by(px(delta));
            }
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.note_article_scroll();
        }
        tv.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// 阅读器 Esc 逐层收起：标注抽屉 → 排版浮层 → 底栏文件夹 → 浮动选区 → 搜索/信息栏 → 选区 → 专注模式。
    fn reader_escape_chain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reader_drawer = self.annotation_drawer_visible();
        let reader_typography = self
            .clip_reader
            .as_ref()
            .is_some_and(|c| c.typography_open);
        let reader_bottom_folder = self
            .clip_reader
            .as_ref()
            .is_some_and(|c| c.bottom_folder_open || c.bottom_tags_expanded);
        if reader_drawer {
            self.set_reader_annotations_visible(false, cx);
        } else if reader_typography {
            if let Some(c) = &mut self.clip_reader {
                c.typography_open = false;
            }
        } else if reader_bottom_folder {
            if let Some(c) = &mut self.clip_reader {
                c.bottom_tags_expanded = false;
                c.bottom_folder_open = false;
            }
        } else if self.clip_reader.as_ref().is_some_and(|c| {
            c.pending_sel.is_some() || c.active_hl_pill_open || c.peek_hl_id.is_some()
        }) {
            self.close_annotation_popover(cx);
        } else if self.navigation.search_open {
            self.dismiss_search_bar(window, cx);
        } else if !self.chrome.inspector_state.collapsed() {
            self.set_inspector_open(false);
        } else if !self.collection.selection.is_empty() {
            self.collection.selection.clear();
            self.load_selection();
        } else if !self.navigation.search_text.trim().is_empty() {
            self.clear_search(window, cx);
        } else if self.clip_focus_mode {
            self.toggle_clip_focus(cx);
        }
        cx.notify();
    }

    /// 快照页 WebView 转发的 Cmd+Z / Cmd+Shift+Z：必须携带当前文章身份，共用同一份文章历史。
    pub(crate) fn apply_snapshot_annotation_history(
        &mut self,
        item_id: &str,
        redo: bool,
        cx: &mut Context<Self>,
    ) {
        let (current_id, snapshot_mode) = self
            .clip_reader
            .as_ref()
            .map(|clip| {
                (
                    clip.item.as_ref().filter(|item| item.id == clip.id).map(|item| item.id.clone()),
                    clip.view_mode == ReaderViewMode::Snapshot && clip.editing_hl.is_none(),
                )
            })
            .unwrap_or((None, false));
        if self.space != AppSpace::Clips
            || self.window_controls.ime_key_consumed.get()
            || self.any_input_composing(cx)
            || !crate::app::keyboard_scope::snapshot_history_matches(
                current_id.as_deref(),
                snapshot_mode,
                item_id,
            )
        {
            return;
        }
        if redo {
            let _ = self.redo_highlight_change(cx);
        } else {
            let _ = self.undo_highlight_change(cx);
        }
    }
}
