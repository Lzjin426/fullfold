//! 运行时按键作用域与快捷键准入契约。
//!
//! 作用域不是展示标签：`ScopeInputs::resolve` 按当前层级（输入法/文本输入 > 模态 >
//! 顶层浮层 > 阅读器/预览 > 只读图库 > 主图库）解析唯一接收者，真实分发与测试共用。

use std::collections::BTreeMap;

use crate::keymap::{self, CommandSpec, KeyMods, ShortcutScope, COMMANDS};
use crate::AppSpace;

/// 需要独占编辑键的原生文本输入归属（含中文输入法组字态）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextEntryOwner {
    TopSearch,
    SearchPanel,
    DialogInput,
    InspectorEdit,
    InspectorTags,
    SidebarInlineEdit,
    FilterHex,
    AppleDate,
    ReaderTagInput,
    ReaderNoteEdit,
    ReaderFind,
    MediaNoteEditor,
}

/// 模态/阻断层类别：吞掉全部后台命令，只允许各自层内已处理的键。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    ShortcutRecording,
    CloseGuard,
    PairPrompt,
    Recapture,
    UpdateDialog,
    Settings,
    Welcome,
    Dialog,
    QuietDialog,
    MigrationDialog,
    QuietVersions,
    RepoPicker,
    VideoLightbox,
    ClipImagesPick,
}

/// Popover / 菜单类顶层浮层：Esc 逐层关闭，其余键（含全部修饰键组合）不穿透后台。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverlayKind {
    Menu,
    InspectorPopover,
    IconPicker,
    AppleMenu,
    Picker,
    ArchiveConfirm,
    SnapshotMenu,
    MediaNotesPanel,
}

/// 只读外部图库来源（全部只读、不允许任何主图库写入/删除/撤回/重做）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadOnlySource {
    Quiet,
    Obsidian,
    Folder,
    Eagle,
    ApplePhotos,
}

impl ReadOnlySource {
    pub(crate) const ALL: &'static [Self] = &[
        Self::Quiet,
        Self::Obsidian,
        Self::Folder,
        Self::Eagle,
        Self::ApplePhotos,
    ];
}

/// 当前唯一按键作用域。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyScope {
    Blocked(BlockKind),
    TextEntry(TextEntryOwner),
    Overlay(OverlayKind),
    Reader,
    Preview,
    ReadOnlyGallery(ReadOnlySource),
    Library,
}

/// 作用域判定输入快照（纯数据，不依赖 GPUI 窗口，可完整单测）。
#[derive(Clone, Copy)]
pub(crate) struct ScopeInputs {
    pub shortcut_recording: bool,
    pub close_guard_open: bool,
    pub pair_prompt_open: bool,
    pub recapture_open: bool,
    pub update_dialog_open: bool,
    pub settings_open: bool,
    pub migration_dialog_open: bool,
    pub welcome_open: bool,
    pub quiet_dialog_open: bool,
    pub quiet_versions_open: bool,
    pub repo_picker_open: bool,
    pub obsidian_picker_open: bool,
    pub search_panel_open: bool,
    pub dialog_open: bool,
    pub dialog_input: bool,
    pub clip_images_pick: bool,
    pub video_lightbox: bool,
    pub media_editor: bool,
    pub media_panel_target: bool,
    pub image_preview: bool,
    pub preview_overlay: bool,
    /// iCloud 照片详情顶栏下拉菜单展开：顶层浮层先于预览接键，Esc 只关菜单。
    pub detail_header_menu_open: bool,
    pub legacy_reader: bool,
    pub search_focused: bool,
    pub inline_folder: bool,
    pub inspector_editing: bool,
    pub inspector_popover: bool,
    pub inspector_popover_tags: bool,
    pub icon_picker_open: bool,
    pub filter_hex_focused: bool,
    pub apple_date_jump: bool,
    pub apple_menu_open: bool,
    pub reader_tag_input: bool,
    pub reader_note_edit: bool,
    pub reader_find_focused: bool,
    pub popup_open: bool,
    pub context_menu_open: bool,
    pub tag_picker_open: bool,
    pub folder_picker_open: bool,
    pub archive_confirm_open: bool,
    pub snapshot_menu_open: bool,
    pub clip_reader_open: bool,
    pub space: AppSpace,
    pub readonly: Option<ReadOnlySource>,
}

impl Default for ScopeInputs {
    fn default() -> Self {
        Self {
            shortcut_recording: false,
            close_guard_open: false,
            pair_prompt_open: false,
            recapture_open: false,
            update_dialog_open: false,
            settings_open: false,
            migration_dialog_open: false,
            welcome_open: false,
            quiet_dialog_open: false,
            quiet_versions_open: false,
            repo_picker_open: false,
            obsidian_picker_open: false,
            search_panel_open: false,
            dialog_open: false,
            dialog_input: false,
            clip_images_pick: false,
            video_lightbox: false,
            media_editor: false,
            media_panel_target: false,
            image_preview: false,
            preview_overlay: false,
            detail_header_menu_open: false,
            legacy_reader: false,
            search_focused: false,
            inline_folder: false,
            inspector_editing: false,
            inspector_popover: false,
            inspector_popover_tags: false,
            icon_picker_open: false,
            filter_hex_focused: false,
            apple_date_jump: false,
            apple_menu_open: false,
            reader_tag_input: false,
            reader_note_edit: false,
            reader_find_focused: false,
            popup_open: false,
            context_menu_open: false,
            tag_picker_open: false,
            folder_picker_open: false,
            archive_confirm_open: false,
            snapshot_menu_open: false,
            clip_reader_open: false,
            space: AppSpace::Clips,
            readonly: None,
        }
    }
}

impl ScopeInputs {
    /// 解析唯一接收者：自上而下短路，任何更底层作用域都无法越过顶层。
    pub(crate) fn resolve(&self) -> KeyScope {
        use BlockKind::*;
        use OverlayKind::*;
        use TextEntryOwner::*;
        if self.shortcut_recording {
            return KeyScope::Blocked(ShortcutRecording);
        }
        if self.close_guard_open {
            return KeyScope::Blocked(CloseGuard);
        }
        if self.pair_prompt_open {
            return KeyScope::Blocked(PairPrompt);
        }
        if self.recapture_open {
            return KeyScope::Blocked(Recapture);
        }
        if self.migration_dialog_open {
            return KeyScope::Blocked(MigrationDialog);
        }
        if self.update_dialog_open {
            return KeyScope::Blocked(UpdateDialog);
        }
        if self.settings_open {
            return KeyScope::Blocked(Settings);
        }
        if self.welcome_open {
            return KeyScope::Blocked(Welcome);
        }
        if self.quiet_dialog_open {
            return KeyScope::Blocked(QuietDialog);
        }
        if self.quiet_versions_open {
            return KeyScope::Blocked(QuietVersions);
        }
        if self.repo_picker_open || self.obsidian_picker_open {
            return KeyScope::Blocked(RepoPicker);
        }
        if self.dialog_open {
            return if self.dialog_input {
                KeyScope::TextEntry(DialogInput)
            } else {
                KeyScope::Blocked(Dialog)
            };
        }
        if self.search_panel_open {
            return KeyScope::TextEntry(SearchPanel);
        }
        if self.clip_images_pick {
            return KeyScope::Blocked(ClipImagesPick);
        }
        if self.media_editor {
            return KeyScope::TextEntry(MediaNoteEditor);
        }
        if self.video_lightbox {
            return KeyScope::Blocked(VideoLightbox);
        }
        // 详情顶栏下拉菜单是预览层之上的顶层浮层：Esc/导航先归它，绝不穿透关详情或切图。
        if self.detail_header_menu_open {
            return KeyScope::Overlay(Menu);
        }
        if self.image_preview || self.preview_overlay || self.legacy_reader {
            return KeyScope::Preview;
        }
        // 原生文本输入：未消费键（空输入退格 / 空历史撤回等）必须在这里停住。
        if self.search_focused {
            return KeyScope::TextEntry(TopSearch);
        }
        if self.inline_folder {
            return KeyScope::TextEntry(SidebarInlineEdit);
        }
        if self.inspector_editing {
            return KeyScope::TextEntry(InspectorEdit);
        }
        if self.inspector_popover_tags {
            return KeyScope::TextEntry(InspectorTags);
        }
        if self.filter_hex_focused {
            return KeyScope::TextEntry(FilterHex);
        }
        if self.apple_date_jump {
            return KeyScope::TextEntry(AppleDate);
        }
        if self.reader_tag_input {
            return KeyScope::TextEntry(ReaderTagInput);
        }
        if self.reader_note_edit {
            return KeyScope::TextEntry(ReaderNoteEdit);
        }
        if self.reader_find_focused {
            return KeyScope::TextEntry(ReaderFind);
        }
        // 顶层浮层/菜单：吞掉修饰键组合，只留 Esc 与菜单内导航。
        if self.icon_picker_open {
            return KeyScope::Overlay(IconPicker);
        }
        if self.inspector_popover {
            return KeyScope::Overlay(InspectorPopover);
        }
        if self.popup_open || self.context_menu_open {
            return KeyScope::Overlay(Menu);
        }
        if self.apple_menu_open {
            return KeyScope::Overlay(AppleMenu);
        }
        if self.tag_picker_open || self.folder_picker_open {
            return KeyScope::Overlay(Picker);
        }
        if self.archive_confirm_open {
            return KeyScope::Overlay(ArchiveConfirm);
        }
        if self.snapshot_menu_open {
            return KeyScope::Overlay(SnapshotMenu);
        }
        if self.media_panel_target {
            return KeyScope::Overlay(MediaNotesPanel);
        }
        if self.clip_reader_open && matches!(self.space, AppSpace::Clips) {
            return KeyScope::Reader;
        }
        if matches!(self.space, AppSpace::Gallery)
            && let Some(source) = self.readonly
        {
            return KeyScope::ReadOnlyGallery(source);
        }
        KeyScope::Library
    }
}

/// 会改写图库数据/状态的命令（矩阵回归用于保证只读与阅读器作用域不能命中）。
pub(crate) fn command_mutates_library(id: &str) -> bool {
    matches!(
        id,
        "item.paste"
            | "item.tag"
            | "item.folder"
            | "item.archive"
            | "item.unarchive"
            | "item.archive_alt"
            | "item.trash"
            | "item.undo"
            | "item.redo"
            | "item.redo_y"
            | "dialog.new_folder"
            | "export.open"
    )
}

const READONLY_ALLOWED: &[&str] = &[
    "search.panel",
    "quick_jump.open",
    "search.find",
    "panel.sidebar",
    "panel.inspector",
    "space.clips",
    "space.gallery",
    "view.zoom_in",
    "view.zoom_out",
    "view.zoom_reset",
    "settings.open",
    "shortcuts.open",
    "item.copy_ai",
    "list.page_down",
    "list.page_up",
    "list.home",
    "list.end",
];

/// 让 `ShortcutScope` 成为真实准入契约：只有当前作用域允许的命令才可匹配。
pub(crate) fn command_allowed_in(scope: KeyScope, spec: &CommandSpec) -> bool {
    use ShortcutScope as S;
    match scope {
        KeyScope::Blocked(_) | KeyScope::TextEntry(_) | KeyScope::Overlay(_) => false,
        KeyScope::ReadOnlyGallery(_) => READONLY_ALLOWED.contains(&spec.id),
        KeyScope::Preview => {
            matches!(spec.scope, S::Preview | S::Global)
                || matches!(
                    spec.id,
                    "item.copy" | "item.copy_ai" | "item.trash" | "panel.inspector" | "shortcuts.open"
                )
        }
        KeyScope::Library => {
            matches!(spec.scope, S::Library | S::Global)
                || matches!(spec.id, "dialog.new_folder" | "view.zoom_reset")
        }
        KeyScope::Reader => {
            matches!(spec.scope, S::Global | S::Reader)
                || matches!(
                    spec.id,
                    "item.copy"
                        | "item.copy_ai"
                        | "item.select_all"
                        | "item.undo"
                        | "item.redo"
                        | "item.redo_y"
                        | "item.archive_alt"
                        | "export.open"
                        | "view.zoom_reset"
                        | "list.page_down"
                        | "list.page_up"
                        | "list.home"
                        | "list.end"
                        | "nav.prev"
                        | "nav.next"
                        | "nav.prev_list"
                        | "nav.next_list"
                )
        }
    }
}

/// 指定作用域下的唯一按键 → 命令匹配入口（展示表与真实分发共用同一份 scope 数据）。
pub(crate) fn matched_command_in(
    scope: KeyScope,
    key: &str,
    mods: KeyMods,
    mac: bool,
    overrides: &BTreeMap<String, String>,
) -> Option<&'static CommandSpec> {
    let matches = |spec: &&CommandSpec| {
        !spec.is_system()
            && command_allowed_in(scope, spec)
            && keymap::command_matches_with(spec.id, key, mods, mac, overrides)
    };
    COMMANDS
        .iter()
        .filter(|spec| overrides.contains_key(spec.id))
        .find(matches)
        .or_else(|| COMMANDS.iter().find(matches))
}

/// 撤回/重做的唯一路由结论：阅读器只动当前文章标注历史，只读/浮层/输入绝不碰后台。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryRoute {
    Reader,
    Library,
    Consume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryOp {
    Undo,
    Redo,
}

pub(crate) fn history_route(scope: KeyScope, op: HistoryOp) -> HistoryRoute {
    match (scope, op) {
        (KeyScope::Reader, _) => HistoryRoute::Reader,
        (KeyScope::Library, HistoryOp::Undo) => HistoryRoute::Library,
        _ => HistoryRoute::Consume,
    }
}

/// 顶层浮层/菜单按键裁决：Esc 关闭；未带修饰键的菜单导航/原生激活保留；其余（尤其全部 Cmd/Ctrl 组合）吞掉。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverlayKeyAction {
    Close,
    MenuNavigate,
    NativeActivate,
    Swallow,
}

pub(crate) fn overlay_key_action(
    key: &str,
    mods: KeyMods,
    ev_held: bool,
    composing: bool,
) -> OverlayKeyAction {
    if composing {
        return OverlayKeyAction::Swallow;
    }
    if key == "escape" && !ev_held {
        return OverlayKeyAction::Close;
    }
    let modified = mods.control || mods.platform || mods.alt || mods.shift;
    if modified {
        return OverlayKeyAction::Swallow;
    }
    match key {
        "enter" | "return" | "space" => OverlayKeyAction::NativeActivate,
        "up" | "down" | "left" | "right" => OverlayKeyAction::MenuNavigate,
        _ => OverlayKeyAction::Swallow,
    }
}

/// 根捕获层 action 阶段记录：按本次结果覆盖「本次 Esc/Enter 是否处于 IME 组字态」。
///
/// gpui `InputState` 的 Escape/Enter action 会在冒泡阶段先 `unmark_text()`，
/// 到 keydown 阶段 `is_composing()` 常常已为 false，因此必须在 action 捕获阶段先记下。
/// 非组字时也要显式写回 false，不能只置 true，否则上一次被提前吞掉的事件残留会污染下一键。
pub(crate) fn record_ime_action(composing: bool, captured: &std::cell::Cell<bool>) {
    captured.set(composing);
}

/// 根捕获层 Enter action：组字态直接停止 action 传播（gpui 随后跳过整个 keydown），
/// 因此这里不得留下交给 keydown 消费的标记，并返回 true 让调用方同步清空局部标记。
///
/// 非组字态会清零旧标记并返回 false，保证「组字 Enter 停传播 → 下一次非组字 Enter/Esc」
/// 不再被残留标记误吞，PressEnter 守卫也能正常提交。
pub(crate) fn capture_ime_enter_action(
    composing: bool,
    captured: &std::cell::Cell<bool>,
) -> bool {
    captured.set(false);
    composing
}

/// PressEnter 提交守卫：只有本次 Enter 的组字捕获标记尚未被消费时才跳过提交。
pub(crate) fn ime_press_enter_blocked(captured: &std::cell::Cell<bool>) -> bool {
    captured.get()
}

/// 根捕获层 keydown 阶段的唯一 IME 裁决：消费 action 阶段记录并决定是否整层吞掉。
///
/// 无论是否命中 Esc/Enter 都清零标记，避免残留影响下一次非组字按键；
/// 组字中的 Esc/Enter/Return 直接吞掉，不关输入层、不丢草稿，也不让
/// `root_popup` 等下层/冒泡监听抢先处理。
pub(crate) fn consume_ime_keydown(
    key: &str,
    captured: &std::cell::Cell<bool>,
    composing_now: bool,
) -> bool {
    let captured = captured.replace(false);
    matches!(key, "escape" | "enter" | "return") && (captured || composing_now)
}

/// 文本输入/浮层内输入框的未消费键裁决：只允许本层显式提交/取消，其余全部停住。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextEntryAction {
    Commit,
    Cancel,
    Swallow,
}

pub(crate) fn text_entry_key_action(
    owner: TextEntryOwner,
    key: &str,
    mods: KeyMods,
    ev_held: bool,
    composing: bool,
) -> TextEntryAction {
    if composing || ev_held {
        return TextEntryAction::Swallow;
    }
    let modified = mods.control || mods.platform || mods.alt || mods.shift;
    if key == "escape" && !modified {
        return TextEntryAction::Cancel;
    }
    if matches!(key, "enter" | "return") && !modified {
        return match owner {
            TextEntryOwner::DialogInput
            | TextEntryOwner::SidebarInlineEdit
            | TextEntryOwner::InspectorTags
            | TextEntryOwner::ReaderNoteEdit => TextEntryAction::Commit,
            _ => TextEntryAction::Swallow,
        };
    }
    TextEntryAction::Swallow
}

/// 只读作用域内是否允许某条命令（真实分发守卫与矩阵测试共用）。
pub(crate) fn readonly_allows_command(spec: &CommandSpec) -> bool {
    command_allowed_in(KeyScope::ReadOnlyGallery(ReadOnlySource::Quiet), spec)
}

#[cfg(test)]
#[path = "../../tests/unit/shortcut_scope_regression_tests.rs"]
mod shortcut_scope_regression_tests;
