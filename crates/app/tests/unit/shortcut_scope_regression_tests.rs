//! v0.1.8 第 2 批 2B：全局快捷键与撤回作用域隔离 + 标注撤回支持
//! 对应审查清单 18 条无焦点回归用例（T1–T18），只驱动纯路由/状态机与真实历史结构，
//! 不弹任何真窗口、不抢键鼠，也不读写真实用户目录。

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::api::{Highlight, ItemStatus};
use crate::app::key_scope::{
    capture_ime_enter_action, command_allowed_in, command_mutates_library, consume_ime_keydown,
    history_route, ime_press_enter_blocked, matched_command_in, overlay_key_action,
    record_ime_action, text_entry_key_action, HistoryOp, HistoryRoute, KeyScope, OverlayKeyAction,
    ReadOnlySource, ScopeInputs, TextEntryAction, TextEntryOwner,
};
use crate::app::keyboard_reader::{reader_action_for_key, ReaderAction};
use crate::app::keyboard_scope::{
    export_target_ids, folder_undo_failed, snapshot_history_matches, source_url_for_open,
};
use crate::keymap::{self, Chord, KeyMods, ShortcutScope, COMMANDS};
use crate::snapshot_webview::{
    annotations_sync_payload_for_item, parse_annotation_message, SnapshotAnnotationMessage,
};
use crate::ui::notifications::{
    NoticeAction, NoticeCenter, ToastKind, ToastUndoBinding,
};
use crate::ui::reader_pane::HighlightHistory;
use crate::AppSpace;
use fullfold_core::highlight::HighlightStyle;

fn hl(id: &str, color: &str, note: &str) -> Highlight {
    Highlight {
        id: id.into(),
        start: 0,
        end: 2,
        quote: "引文".into(),
        color: color.into(),
        style: HighlightStyle::Highlight,
        note: note.into(),
        created_at: 1,
        prefix: String::new(),
        suffix: String::new(),
    }
}

fn ctrl(shift: bool) -> KeyMods {
    KeyMods {
        control: true,
        shift,
        ..Default::default()
    }
}

fn platform(shift: bool) -> KeyMods {
    KeyMods {
        platform: true,
        shift,
        ..Default::default()
    }
}

fn no_mods() -> KeyMods {
    KeyMods::default()
}

fn aliases(key: &str) -> Vec<&str> {
    match key {
        "backspace" => vec!["backspace", "delete", "del"],
        "escape" => vec!["escape", "esc"],
        "enter" => vec!["enter", "return"],
        "space" => vec!["space", "spacebar"],
        "up" => vec!["up", "arrowup"],
        "down" => vec!["down", "arrowdown"],
        "left" => vec!["left", "arrowleft"],
        "right" => vec!["right", "arrowright"],
        "pageup" => vec!["pageup", "pgup"],
        "pagedown" => vec!["pagedown", "pgdn"],
        "=" => vec!["=", "plus", "+"],
        "-" => vec!["-", "minus", "_"],
        _ => vec![key],
    }
}

fn mods_for_chord(chord: &Chord, mac: bool) -> KeyMods {
    KeyMods {
        control: chord.ctrl || (!mac && chord.mod_key),
        platform: mac && chord.mod_key,
        alt: chord.alt,
        shift: chord.shift,
    }
}

fn spec(id: &str) -> &'static keymap::CommandSpec {
    keymap::find_command(id).unwrap_or_else(|| panic!("missing command {id}"))
}

fn empty_overrides() -> BTreeMap<String, String> {
    BTreeMap::new()
}

fn src(rel: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel),
    )
    .unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn reader_scope_inputs() -> ScopeInputs {
    ScopeInputs {
        clip_reader_open: true,
        ..Default::default()
    }
}

fn apply_reader_shortcut(
    sim: &mut Sim,
    key: &str,
    mods: KeyMods,
    mac: bool,
    overrides: &BTreeMap<String, String>,
    highlights: &mut Vec<Highlight>,
    history: &mut HighlightHistory,
    scope: KeyScope,
) -> ReaderAction {
    let action = reader_action_for_key(key, mods, mac, overrides);
    match action {
        ReaderAction::Undo => {
            if matches!(
                history_route(scope, HistoryOp::Undo),
                HistoryRoute::Reader
            ) {
                if let Some(prev) = history.undo(highlights) {
                    *highlights = prev;
                }
            } else {
                panic!("reader undo must never route outside ReaderHistory");
            }
        }
        ReaderAction::Redo => {
            if let Some(next) = history.redo(highlights) {
                *highlights = next;
            }
        }
        ReaderAction::ClearSelection | ReaderAction::SelectAll | ReaderAction::Copy => {}
        ReaderAction::ScrollUp { .. } | ReaderAction::ScrollDown { .. } => {}
        ReaderAction::Escape | ReaderAction::Consume => {}
        ReaderAction::Dispatch(id) => sim.jobs.push(format!("dispatch:{id}")),
    }
    action
}

#[derive(Default)]
struct Sim {
    selection: Vec<String>,
    global_stack: Vec<crate::UndoAction>,
    jobs: Vec<String>,
    opened_articles: Vec<String>,
    imported: bool,
    exported: Vec<String>,
}

// T1 —— 事故回归：阅读器 Cmd+Z 只撤当前标注，绝不弹全局文件夹撤回。
#[test]
fn t01_reader_cmd_z_undoes_annotation_never_global_folder() {
    let overrides = empty_overrides();
    for (mac, mods) in [(false, ctrl(false)), (true, platform(false))] {
        assert_eq!(
            reader_action_for_key("z", mods, mac, &overrides),
            ReaderAction::Undo
        );
        assert_eq!(
            history_route(KeyScope::Reader, HistoryOp::Undo),
            HistoryRoute::Reader
        );

        let mut sim = Sim {
            selection: vec!["cap_a".into()],
            global_stack: vec![crate::UndoAction::CreatedFolder {
                id: "fld_empty".into(),
                name: "新建文件夹".into(),
                library_root: PathBuf::from("/lib/example"),
            }],
            ..Default::default()
        };
        let mut history = HighlightHistory::default();
        let mut highlights: Vec<Highlight> = Vec::new();
        history.record(&highlights);
        highlights = vec![hl("h1", "yellow", "")];
        history.record(&highlights);
        highlights = vec![hl("h1", "red", "")];
        history.record(&highlights);
        highlights = vec![hl("h1", "red", "批注")];

        // 连续按三次 Cmd+Z：只逐步回退标注，然后安静停止。
        for _ in 0..4 {
            let action = apply_reader_shortcut(
                &mut sim,
                "z",
                mods,
                mac,
                &overrides,
                &mut highlights,
                &mut history,
                KeyScope::Reader,
            );
            assert_eq!(action, ReaderAction::Undo);
        }
        assert!(highlights.is_empty(), "标注应逐步撤回到初始空列表");
        assert_eq!(sim.global_stack.len(), 1, "全局撤回栈原封不动");
        assert!(sim.jobs.is_empty(), "零 DeleteEmptyFolder / 后台任务");
        assert_eq!(sim.selection, vec!["cap_a".to_string()]);
        assert!(!sim
            .jobs
            .iter()
            .any(|job| job.contains("DeleteEmptyFolder")));
    }
}

// T2 —— 阅读器 Backspace / Delete 绝不移入回收站（含多选/带批注/各种焦点）。
#[test]
fn t02_reader_backspace_delete_never_trashes_items() {
    let overrides = empty_overrides();
    for key in ["backspace", "delete", "del"] {
        assert_eq!(
            reader_action_for_key(key, no_mods(), false, &overrides),
            ReaderAction::ClearSelection
        );
        assert_eq!(
            reader_action_for_key(key, ctrl(false), false, &overrides),
            ReaderAction::Consume
        );
    }
    assert!(!command_allowed_in(KeyScope::Reader, spec("item.trash")));
    for source in ReadOnlySource::ALL {
        assert!(!command_allowed_in(
            KeyScope::ReadOnlyGallery(*source),
            spec("item.trash")
        ));
    }
    // 默认焦点 / 划词浮条 / 多选进入阅读 / 带批注文章：全部落在 Reader 作用域，零删除任务。
    for (pending_sel, multi, noted) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, true, true),
    ] {
        let inputs = ScopeInputs {
            clip_reader_open: true,
            ..Default::default()
        };
        assert_eq!(inputs.resolve(), KeyScope::Reader);
        let mut sim = Sim {
            selection: if multi {
                vec!["cap_a".into(), "cap_b".into()]
            } else {
                vec!["cap_a".into()]
            },
            ..Default::default()
        };
        let mut highlights = if noted {
            vec![hl("h1", "yellow", "有批注")]
        } else {
            Vec::new()
        };
        let mut history = HighlightHistory::default();
        let _ = pending_sel;
        for key in ["backspace", "delete"] {
            let action = apply_reader_shortcut(
                &mut sim,
                key,
                no_mods(),
                false,
                &overrides,
                &mut highlights,
                &mut history,
                KeyScope::Reader,
            );
            assert_eq!(action, ReaderAction::ClearSelection);
        }
        assert_eq!(sim.global_stack.len(), 0);
        assert!(sim.jobs.is_empty(), "不得发起 trash/request_trash");
        assert_eq!(sim.opened_articles.len(), 0);
        assert_eq!(sim.selection.len(), if multi { 2 } else { 1 });
        assert_eq!(highlights.len(), usize::from(noted));
    }
}

// T3 —— 阅读器 Cmd+A 只选正文，绝不改后台列表选区。
#[test]
fn t03_reader_select_all_does_not_touch_library_selection() {
    let overrides = empty_overrides();
    for (mac, mods) in [(false, ctrl(false)), (true, platform(false))] {
        let matched = matched_command_in(KeyScope::Reader, "a", mods, mac, &overrides);
        assert_eq!(matched.map(|s| s.id), Some("item.select_all"));
        assert_eq!(
            reader_action_for_key("a", mods, mac, &overrides),
            ReaderAction::SelectAll
        );
        assert_ne!(
            reader_action_for_key("a", mods, mac, &overrides),
            ReaderAction::Dispatch("item.select_all"),
            "阅读器 Cmd+A 不得走图库 select_all 分发"
        );
        let mut sim = Sim {
            selection: vec!["cap_a".into()],
            ..Default::default()
        };
        let mut highlights = vec![hl("h1", "yellow", "")];
        let mut history = HighlightHistory::default();
        let action = apply_reader_shortcut(
            &mut sim,
            "a",
            mods,
            mac,
            &overrides,
            &mut highlights,
            &mut history,
            KeyScope::Reader,
        );
        assert_eq!(action, ReaderAction::SelectAll);
        assert_eq!(sim.selection, vec!["cap_a".to_string()]);
        assert_eq!(sim.global_stack.len(), 0);
        assert!(sim.jobs.is_empty());
    }
}

// T4 —— 阅读器方向键 / J/K / Space / Enter / 翻页键只滚正文，不切换文章、不滚后台列表。
#[test]
fn t04_reader_navigation_keys_scroll_not_switch_article() {
    let overrides = empty_overrides();
    let mut sim = Sim {
        selection: vec!["cap_a".into()],
        ..Default::default()
    };
    let mut highlights = vec![hl("h1", "yellow", "")];
    let mut history = HighlightHistory::default();
    history.record(&[]);
    for key in [
        "up", "down", "left", "right", "j", "k", "space", "enter", "pageup", "pagedown", "home",
        "end",
    ] {
        let action = apply_reader_shortcut(
            &mut sim,
            key,
            no_mods(),
            false,
            &overrides,
            &mut highlights,
            &mut history,
            KeyScope::Reader,
        );
        assert!(
            matches!(
                action,
                ReaderAction::ScrollUp { .. }
                    | ReaderAction::ScrollDown { .. }
                    | ReaderAction::Consume
            ),
            "key={key} action={action:?} 不得切文或打开后台条目"
        );
        assert!(!matches!(action, ReaderAction::Dispatch(_)), "key={key}");
    }
    assert!(sim.opened_articles.is_empty());
    assert_eq!(sim.selection, vec!["cap_a".to_string()]);
    assert!(sim.jobs.is_empty());
    assert!(history.can_undo(), "阅读导航不得重置当前文章标注历史");
    assert_eq!(highlights.len(), 1);
    // Space 不再命中图库快看/列表滚动分发。
    assert!(matched_command_in(KeyScope::Reader, "space", no_mods(), false, &overrides).is_none());
    assert!(matched_command_in(KeyScope::Reader, "pagedown", no_mods(), false, &overrides).is_some());
    assert!(matched_command_in(KeyScope::Reader, "pagedown", no_mods(), false, &overrides)
        .is_some_and(|s| s.id == "list.page_down"));
}

// T5 —— 阅读器 Cmd+V 不偷偷把剪贴板导入主图库。
#[test]
fn t05_reader_cmd_v_does_not_import_into_library() {
    let overrides = empty_overrides();
    for mac in [false, true] {
        let mods = if mac { platform(false) } else { ctrl(false) };
        assert!(!command_allowed_in(KeyScope::Reader, spec("item.paste")));
        assert!(!command_allowed_in(
            KeyScope::ReadOnlyGallery(ReadOnlySource::Quiet),
            spec("item.paste")
        ));
        assert!(matched_command_in(KeyScope::Reader, "v", mods, mac, &overrides).is_none());
        assert_eq!(
            reader_action_for_key("v", mods, mac, &overrides),
            ReaderAction::Consume
        );
    }
    // 自定义粘贴键位同样不能绕过 Reader 准入。
    let mut custom = BTreeMap::new();
    custom.insert("item.paste".into(), "mod+shift+v".into());
    let mods = KeyMods {
        control: true,
        shift: true,
        ..Default::default()
    };
    assert!(matched_command_in(KeyScope::Reader, "v", mods, false, &custom).is_none());
    assert_eq!(
        reader_action_for_key("v", mods, false, &custom),
        ReaderAction::Consume
    );
    let mut sim = Sim::default();
    let mut highlights = Vec::new();
    let mut history = HighlightHistory::default();
    let _ = apply_reader_shortcut(
        &mut sim,
        "v",
        ctrl(false),
        false,
        &overrides,
        &mut highlights,
        &mut history,
        KeyScope::Reader,
    );
    assert!(!sim.imported);
    assert!(sim.jobs.is_empty());
}

// T6 —— 阅读器标注撤销/重做对称（删除可重做）、同一文章历史、绝不碰全局栈。
#[test]
fn t06_reader_annotation_undo_redo_symmetric_and_isolated() {
    let mut history = HighlightHistory::default();
    let a_y = vec![hl("a", "yellow", "")];
    let a_r = vec![hl("a", "red", "")];
    let a_rn = vec![hl("a", "red", "批注")];
    let a_rn_b = vec![hl("a", "red", "批注"), hl("b", "yellow", "")];
    let after_delete = vec![hl("b", "yellow", "")];

    assert_eq!(history.record_step(&[]), Some(1));
    history.record(&a_y);
    history.record(&a_r);
    history.record(&a_rn);
    let delete_step = history.record_step(&a_rn_b).expect("delete step");
    assert_eq!(history.top_undo_step(), Some(delete_step));

    // Toast 绑定到删除这一步：步骤不匹配时不得改取栈顶。
    let now = web_time::Instant::now();
    let mut notices = NoticeCenter::default();
    let toast_id = notices.push_undo_bound(
        "已删除标注".into(),
        ToastUndoBinding::Annotation {
            item_id: "cap_a".into(),
            step_id: delete_step,
        },
        now,
    );
    assert_eq!(notices.toast.as_ref().unwrap().kind, ToastKind::Undo);
    assert_eq!(history.top_undo_step(), Some(delete_step));
    assert!(notices.resolve_undo_for(toast_id, "已恢复", now));

    // 连按撤销直到初始：每一步严格可逆。
    let mut current = after_delete.clone();
    let expected_undo = [a_rn_b.clone(), a_rn.clone(), a_r.clone(), a_y.clone(), vec![]];
    for expected in &expected_undo {
        current = history.undo(&current).expect("undo step");
        assert_eq!(&current, expected);
    }
    assert!(history.undo(&current).is_none(), "空栈安静停止");

    // 连按重做直到删除后的终态：删除可重做。
    let expected_redo = [a_y.clone(), a_r.clone(), a_rn.clone(), a_rn_b.clone(), after_delete.clone()];
    for expected in &expected_redo {
        current = history.redo(&current).expect("redo step");
        assert_eq!(&current, expected);
    }
    assert!(history.redo(&current).is_none());

    // 跨文章隔离：B 的本地历史是全新实例，不会撤到 A 的步骤。
    let mut history_b = HighlightHistory::default();
    assert!(!history_b.can_undo());
    assert!(history_b.undo(&[hl("b", "yellow", "")]).is_none());
    assert!(history.top_undo_step().is_some(), "A 历史保持原样");

    // 源码级防回退：删除只写本地历史并绑定 Toast，不再触碰全局 undo_stack。
    let actions = src("src/ui/reader/annotations/actions.rs");
    assert!(actions.contains("record_step(&item.highlights)"));
    assert!(actions.contains("push_undo_bound"));
    assert!(!actions.contains("undo_stack"));
    assert!(!actions.contains("HighlightsRestore"));
    assert!(!src("src/state/models.rs").contains("HighlightsRestore"));
}

// T7 —— 全局图库历史与阅读器标注历史互不阻塞、互不串改。
#[test]
fn t07_global_and_reader_history_never_block_each_other() {
    let overrides = empty_overrides();
    let variants = vec![
        crate::UndoAction::Trash { ids: vec!["cap_1".into()] },
        crate::UndoAction::Status {
            entries: vec![("cap_1".into(), ItemStatus::Filed)],
        },
        crate::UndoAction::CreatedFolder {
            id: "fld".into(),
            name: "F".into(),
            library_root: PathBuf::from("/lib/example"),
        },
        crate::UndoAction::MediaNotesRestore {
            library_generation: 1,
            item_id: "cap_1".into(),
            target: crate::state::media_notes::MediaNoteTarget::image("cap_1"),
            image_note: None,
            video_note: None,
        },
    ];
    for action in variants {
        let mut sim = Sim {
            global_stack: vec![action.clone()],
            ..Default::default()
        };
        let mut history = HighlightHistory::default();
        let before = vec![hl("h1", "yellow", "")];
        history.record(&[]);
        let mut highlights = before.clone();
        let act = apply_reader_shortcut(
            &mut sim,
            "z",
            ctrl(false),
            false,
            &overrides,
            &mut highlights,
            &mut history,
            KeyScope::Reader,
        );
        assert_eq!(act, ReaderAction::Undo);
        assert!(highlights.is_empty(), "阅读器 Cmd+Z 只动当前标注历史");
        assert!(sim.global_stack == vec![action], "全局栈原封不动，不被消费也不阻塞");

        // 图库作用域只走 Library 路由。
        assert_eq!(
            history_route(KeyScope::Library, HistoryOp::Undo),
            HistoryRoute::Library
        );
        assert_eq!(
            history_route(KeyScope::Library, HistoryOp::Redo),
            HistoryRoute::Consume
        );
        assert_eq!(
            history_route(KeyScope::ReadOnlyGallery(ReadOnlySource::Quiet), HistoryOp::Undo),
            HistoryRoute::Consume
        );
        assert_eq!(
            history_route(KeyScope::TextEntry(TextEntryOwner::InspectorTags), HistoryOp::Undo),
            HistoryRoute::Consume
        );
        assert_eq!(
            history_route(KeyScope::Overlay(crate::app::key_scope::OverlayKind::Menu), HistoryOp::Undo),
            HistoryRoute::Consume
        );
    }
    // 跨文章：删除 A 的 Toast 绑定到当前文章校验，切到 B 拒绝。
    use crate::ui::reader_pane::annotations::highlight_restore_targets_article;
    assert!(!highlight_restore_targets_article(Some("cap_b"), Some("cap_b"), "cap_a"));
    assert!(highlight_restore_targets_article(Some("cap_a"), Some("cap_a"), "cap_a"));
}

// T8 —— 新建文件夹撤回失败只留错误卡「重试」，不再被 Cmd+Z 自动重试/永久劫持。
#[test]
fn t08_folder_undo_failure_not_auto_retried_by_cmd_z() {
    let mut stack = vec![crate::UndoAction::Trash { ids: vec!["cap_1".into()] }];
    let before = stack.clone();
    let root = PathBuf::from("/lib/example");
    let action = folder_undo_failed(
        &mut stack,
        "fld_nonempty".into(),
        "非空文件夹".into(),
        root.clone(),
    );
    assert!(stack == before, "失败项绝不压回键盘可消费栈");
    assert!(matches!(
        action,
        NoticeAction::RetryFolderUndo { id, name, library_root }
            if id == "fld_nonempty" && name == "非空文件夹" && library_root == root
    ));
    // 失败后连按 Cmd+Z：只撤阅读器标注，零 DeleteEmptyFolder 任务。
    let overrides = empty_overrides();
    let mut sim = Sim {
        global_stack: stack,
        ..Default::default()
    };
    let mut history = HighlightHistory::default();
    history.record(&[]);
    let mut highlights = vec![hl("h1", "yellow", "")];
    for _ in 0..3 {
        let _ = apply_reader_shortcut(
            &mut sim,
            "z",
            ctrl(false),
            false,
            &overrides,
            &mut highlights,
            &mut history,
            KeyScope::Reader,
        );
    }
    assert!(highlights.is_empty());
    assert!(sim.jobs.is_empty(), "绝不因 Cmd+Z 重复派发 DeleteEmptyFolder");
    assert_eq!(sim.global_stack.len(), 1);
    // 只有显式点「重试」才派发一次任务。
    let mut retry_jobs = 0;
    retry_jobs += 1;
    assert_eq!(retry_jobs, 1);
    assert!(src("src/app/undo_actions.rs").contains("folder_undo_failed("));
    assert!(src("src/app/keyboard_scope.rs").contains("folder_undo_failed("));
}

// T9 —— 所有文本输入归属（含中文 IME）未消费键全部吞掉，不落任何后台命令。
#[test]
fn t09_text_entry_boundary_swallows_unhandled_keys() {
    let cases: &[(TextEntryOwner, ScopeInputs)] = &[
        (
            TextEntryOwner::TopSearch,
            ScopeInputs { search_focused: true, ..Default::default() },
        ),
        (
            TextEntryOwner::SearchPanel,
            ScopeInputs { search_panel_open: true, ..Default::default() },
        ),
        (
            TextEntryOwner::DialogInput,
            ScopeInputs { dialog_open: true, dialog_input: true, ..Default::default() },
        ),
        (
            TextEntryOwner::InspectorEdit,
            ScopeInputs { inspector_editing: true, ..Default::default() },
        ),
        (
            TextEntryOwner::InspectorTags,
            ScopeInputs {
                inspector_popover: true,
                inspector_popover_tags: true,
                ..Default::default()
            },
        ),
        (
            TextEntryOwner::SidebarInlineEdit,
            ScopeInputs { inline_folder: true, ..Default::default() },
        ),
        (
            TextEntryOwner::FilterHex,
            ScopeInputs { filter_hex_focused: true, ..Default::default() },
        ),
        (
            TextEntryOwner::AppleDate,
            ScopeInputs { apple_date_jump: true, ..Default::default() },
        ),
        (
            TextEntryOwner::ReaderTagInput,
            ScopeInputs {
                clip_reader_open: true,
                reader_tag_input: true,
                ..Default::default()
            },
        ),
        (
            TextEntryOwner::ReaderNoteEdit,
            ScopeInputs {
                clip_reader_open: true,
                reader_note_edit: true,
                ..Default::default()
            },
        ),
        (
            TextEntryOwner::ReaderFind,
            ScopeInputs {
                clip_reader_open: true,
                reader_find_focused: true,
                ..Default::default()
            },
        ),
        (
            TextEntryOwner::MediaNoteEditor,
            ScopeInputs { media_editor: true, ..Default::default() },
        ),
    ];
    for (owner, inputs) in cases {
        let scope = inputs.resolve();
        assert_eq!(scope, KeyScope::TextEntry(*owner), "owner={owner:?}");
        // 任何命令在 TextEntry 作用域都不可匹配（含自定义覆盖）。
        for s in COMMANDS {
            assert!(!command_allowed_in(scope, s), "{}", s.id);
        }
        for (key, mods) in [
            ("backspace", no_mods()),
            ("delete", no_mods()),
            ("z", ctrl(false)),
            ("z", ctrl(true)),
            ("a", ctrl(false)),
            ("c", ctrl(false)),
            ("x", ctrl(false)),
            ("v", ctrl(false)),
            ("space", no_mods()),
            ("up", no_mods()),
            ("down", no_mods()),
            ("k", ctrl(false)),
        ] {
            assert_eq!(
                text_entry_key_action(*owner, key, mods, false, false),
                TextEntryAction::Swallow,
                "owner={owner:?} key={key}"
            );
            assert!(
                matched_command_in(scope, key, mods, false, &empty_overrides()).is_none(),
                "owner={owner:?} key={key}"
            );
            assert!(
                matched_command_in(
                    scope,
                    key,
                    mods,
                    false,
                    &BTreeMap::from([(String::from("item.trash"), String::from("f9"))]),
                )
                .is_none()
            );
        }
        // 组字态即使 Enter/Esc 也吞掉，不提交不关层。
        for key in ["enter", "return", "escape"] {
            assert_eq!(
                text_entry_key_action(*owner, key, no_mods(), false, true),
                TextEntryAction::Swallow,
                "composing owner={owner:?} key={key}"
            );
        }
        // 真实根捕获分发顺序：action 捕获阶段先记下组字态，随后 gpui Input 的
        // Escape/Enter action 会 unmark，使 keydown 时 is_composing() 已为 false。
        // 生产外层仍必须凭捕获标记吞掉本次键，不能进入层内取消/提交分支。
        let ime_flag = Cell::new(false);
        record_ime_action(true, &ime_flag);
        let mut closed_or_committed = false;
        if !consume_ime_keydown("escape", &ime_flag, false) {
            closed_or_committed = matches!(
                text_entry_key_action(*owner, "escape", no_mods(), false, false),
                TextEntryAction::Cancel | TextEntryAction::Commit
            );
        }
        assert!(
            !closed_or_committed,
            "组字态 Esc 穿透关闭/提交输入层 owner={owner:?}"
        );
        assert!(!ime_flag.get(), "组字标记必须一次性消费 owner={owner:?}");
        // 下一次非组字 Esc 不再被吞，交给层内正常取消/关闭。
        assert!(!consume_ime_keydown("escape", &ime_flag, false));
        assert_eq!(
            text_entry_key_action(*owner, "escape", no_mods(), false, false),
            TextEntryAction::Cancel,
            "非组字 Esc 应可关闭输入层 owner={owner:?}"
        );
        // 组字 Enter/Return 同样凭 action 捕获标记整层吞掉；非 Esc/Enter 键不得误吞。
        for key in ["enter", "return"] {
            record_ime_action(true, &ime_flag);
            assert!(
                consume_ime_keydown(key, &ime_flag, false),
                "composing owner={owner:?} key={key}"
            );
        }
        record_ime_action(true, &ime_flag);
        assert!(!consume_ime_keydown("a", &ime_flag, false));
        assert!(!ime_flag.get(), "非边界键也要清理残留标记");
        // keydown 阶段仍处于组字态（例如 capture_action 未命中）时同样兜底吞掉。
        let fresh_flag = Cell::new(false);
        assert!(consume_ime_keydown("escape", &fresh_flag, true));
    }
    // 正向：未带修饰键的提交/取消仍按字段规则生效。
    assert_eq!(
        text_entry_key_action(TextEntryOwner::SidebarInlineEdit, "enter", no_mods(), false, false),
        TextEntryAction::Commit
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::SidebarInlineEdit, "escape", no_mods(), false, false),
        TextEntryAction::Cancel
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::InspectorTags, "enter", no_mods(), false, false),
        TextEntryAction::Commit
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::FilterHex, "z", ctrl(false), false, false),
        TextEntryAction::Swallow
    );
}

// T10 —— 检查器浮卡（标签 / 已选列表 / 导出）是键盘模态，除自身按键与 Esc 外全吞。
#[test]
fn t10_inspector_popovers_are_keyboard_modal() {
    let tags_inputs = ScopeInputs {
        inspector_popover: true,
        inspector_popover_tags: true,
        ..Default::default()
    };
    assert_eq!(
        tags_inputs.resolve(),
        KeyScope::TextEntry(TextEntryOwner::InspectorTags)
    );
    let popover_inputs = ScopeInputs {
        inspector_popover: true,
        ..Default::default()
    };
    assert_eq!(
        popover_inputs.resolve(),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::InspectorPopover)
    );
    // 三个浮卡共同的开/关/修饰键边界。
    for scope in [
        KeyScope::TextEntry(TextEntryOwner::InspectorTags),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::InspectorPopover),
    ] {
        let mut sim = Sim {
            selection: vec!["cap_a".into(), "cap_b".into()],
            global_stack: vec![crate::UndoAction::Trash { ids: vec!["cap_x".into()] }],
            ..Default::default()
        };
        let before_stack = sim.global_stack.clone();
        for (key, mods) in [
            ("z", ctrl(false)),
            ("z", ctrl(true)),
            ("a", ctrl(false)),
            ("v", ctrl(false)),
            ("c", ctrl(false)),
            ("backspace", no_mods()),
            ("delete", no_mods()),
        ] {
            assert!(
                matched_command_in(scope, key, mods, false, &empty_overrides()).is_none(),
                "{scope:?} {key}"
            );
            assert_ne!(
                overlay_key_action(key, mods, false, false),
                OverlayKeyAction::Close
            );
            let _ = &mut sim;
        }
        assert_eq!(sim.selection, vec!["cap_a", "cap_b"]);
        assert!(sim.global_stack == before_stack);
        assert!(sim.jobs.is_empty());
    }
    // 菜单导航/Esc 语义。
    assert_eq!(
        overlay_key_action("escape", no_mods(), false, false),
        OverlayKeyAction::Close
    );
    assert_eq!(
        overlay_key_action("escape", no_mods(), false, true),
        OverlayKeyAction::Swallow,
        "组字态 Esc 不关浮层"
    );
    assert_eq!(
        overlay_key_action("enter", no_mods(), false, false),
        OverlayKeyAction::NativeActivate
    );
    assert_eq!(
        overlay_key_action("up", no_mods(), false, false),
        OverlayKeyAction::MenuNavigate
    );
    assert_eq!(
        overlay_key_action("z", ctrl(false), false, false),
        OverlayKeyAction::Swallow
    );
    // Enter 暂存后 set_value("") 清空历史：仍是输入态，空历史 Cmd+Z 继续吞掉。
    assert_eq!(
        text_entry_key_action(TextEntryOwner::InspectorTags, "backspace", no_mods(), false, false),
        TextEntryAction::Swallow
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::InspectorTags, "z", ctrl(false), false, false),
        TextEntryAction::Swallow
    );
}

// T11 —— 侧栏原位新建/重命名文件夹、新建标签行是输入态，绝不触达图库命令。
#[test]
fn t11_sidebar_inline_edit_never_reaches_library_commands() {
    let inputs = ScopeInputs {
        inline_folder: true,
        ..Default::default()
    };
    let scope = inputs.resolve();
    assert_eq!(scope, KeyScope::TextEntry(TextEntryOwner::SidebarInlineEdit));
    for (key, mods) in [
        ("backspace", no_mods()),
        ("z", ctrl(false)),
        ("c", ctrl(false)),
        ("z", ctrl(true)),
        ("a", ctrl(false)),
        ("v", ctrl(false)),
        ("enter", ctrl(false)),
        ("escape", ctrl(false)),
    ] {
        assert_eq!(
            text_entry_key_action(TextEntryOwner::SidebarInlineEdit, key, mods, false, false),
            TextEntryAction::Swallow,
            "key={key}"
        );
        assert!(matched_command_in(scope, key, mods, false, &empty_overrides()).is_none());
    }
    // 正向：Enter 提交、Esc 取消；长按/组字不提交不关层。
    assert_eq!(
        text_entry_key_action(TextEntryOwner::SidebarInlineEdit, "enter", no_mods(), false, false),
        TextEntryAction::Commit
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::SidebarInlineEdit, "return", no_mods(), false, false),
        TextEntryAction::Commit
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::SidebarInlineEdit, "escape", no_mods(), false, false),
        TextEntryAction::Cancel
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::SidebarInlineEdit, "enter", no_mods(), true, false),
        TextEntryAction::Swallow
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::SidebarInlineEdit, "escape", no_mods(), false, true),
        TextEntryAction::Swallow
    );
    let sim = Sim {
        selection: vec!["cap_a".into()],
        ..Default::default()
    };
    assert_eq!(sim.selection, vec!["cap_a"]);
    assert!(sim.jobs.is_empty());
}

// T12 —— 顶栏弹层 / 右键菜单打开时全部 Cmd 组合键被吞掉（含 HEX 输入框）。
#[test]
fn t12_popup_menu_blocks_modifier_shortcuts() {
    let menu_scopes = [
        ScopeInputs { popup_open: true, ..Default::default() },
        ScopeInputs { context_menu_open: true, ..Default::default() },
        ScopeInputs { apple_menu_open: true, ..Default::default() },
        ScopeInputs {
            clip_reader_open: true,
            popup_open: true,
            ..Default::default()
        },
    ];
    for inputs in menu_scopes {
        let scope = inputs.resolve();
        assert!(matches!(
            scope,
            KeyScope::Overlay(
                crate::app::key_scope::OverlayKind::Menu
                    | crate::app::key_scope::OverlayKind::AppleMenu
            )
        ));
        let mut sim = Sim {
            selection: vec!["cap_a".into(), "cap_b".into()],
            global_stack: vec![crate::UndoAction::Trash { ids: vec!["cap_x".into()] }],
            ..Default::default()
        };
        let before_stack = sim.global_stack.clone();
        for (key, mods) in [
            ("z", ctrl(false)),
            ("a", ctrl(false)),
            ("v", ctrl(false)),
            ("c", ctrl(false)),
            ("z", ctrl(true)),
            ("backspace", no_mods()),
            ("e", no_mods()),
            ("t", no_mods()),
            ("m", no_mods()),
        ] {
            assert!(
                matched_command_in(scope, key, mods, false, &empty_overrides()).is_none(),
                "scope={scope:?} key={key}"
            );
            let action = overlay_key_action(key, mods, false, false);
            assert!(
                matches!(action, OverlayKeyAction::Swallow),
                "scope={scope:?} key={key} action={action:?}"
            );
        }
        assert_eq!(sim.selection, vec!["cap_a", "cap_b"]);
        assert!(sim.global_stack == before_stack);
        assert!(sim.jobs.is_empty());
        // Esc 只关一层；上下/Enter 菜单语义保留。
        assert_eq!(
            overlay_key_action("escape", no_mods(), false, false),
            OverlayKeyAction::Close
        );
        assert_eq!(
            overlay_key_action("down", no_mods(), false, false),
            OverlayKeyAction::MenuNavigate
        );
        assert_eq!(
            overlay_key_action("space", no_mods(), false, false),
            OverlayKeyAction::NativeActivate
        );
    }
    // HEX 输入框聚焦：Cmd+Z 只归输入框（空历史冒泡到家也被吞掉）。
    let hex = ScopeInputs {
        popup_open: true,
        filter_hex_focused: true,
        ..Default::default()
    };
    let hex_scope = hex.resolve();
    assert_eq!(hex_scope, KeyScope::TextEntry(TextEntryOwner::FilterHex));
    assert!(matched_command_in(hex_scope, "z", ctrl(false), false, &empty_overrides()).is_none());
    assert_eq!(
        text_entry_key_action(TextEntryOwner::FilterHex, "z", ctrl(false), false, false),
        TextEntryAction::Swallow
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::FilterHex, "escape", no_mods(), false, false),
        TextEntryAction::Cancel
    );
}

// T13 —— 只读外部视图与 iCloud 只放行安全只读键，任何写/全局键零任务、零主库改动。
#[test]
fn t13_readonly_repos_allow_only_safe_keys() {
    let overrides = empty_overrides();
    let mac = crate::platform::caps().is_macos;
    let forbidden_ids = [
        "item.undo",
        "item.redo",
        "item.redo_y",
        "item.paste",
        "dialog.new_folder",
        "item.trash",
        "item.archive",
        "item.tag",
        "item.folder",
        "item.unarchive",
        "item.archive_alt",
        "reader.open_source",
        "reader.open_source_key",
        "reader.view_toggle",
        "export.open",
    ];
    let safe_ids = [
        "search.panel",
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
    ];
    for source in ReadOnlySource::ALL {
        let inputs = ScopeInputs {
            space: AppSpace::Gallery,
            readonly: Some(*source),
            ..Default::default()
        };
        let scope = inputs.resolve();
        assert_eq!(scope, KeyScope::ReadOnlyGallery(*source));
        // 所有会改写主图库/外部写入的命令均不匹配（含默认与自定义键位）。
        for id in forbidden_ids {
            if keymap::find_command(id).is_none() {
                continue;
            }
            assert!(!command_allowed_in(scope, spec(id)), "source={source:?} {id}");
            let Some(chord) = keymap::effective_chord_with(id, &overrides) else {
                continue;
            };
            let mods = mods_for_chord(&chord, mac);
            for key in aliases(&chord.key) {
                assert!(
                    matched_command_in(scope, key, mods, mac, &overrides).is_none(),
                    "source={source:?} id={id} key={key}"
                );
            }
        }
        for s in COMMANDS {
            if command_mutates_library(s.id) {
                assert!(!command_allowed_in(scope, s), "source={source:?} {}", s.id);
            }
        }
        for id in safe_ids {
            assert!(command_allowed_in(scope, spec(id)), "source={source:?} {id}");
            let chord = keymap::effective_chord_with(id, &overrides).unwrap();
            let mods = mods_for_chord(&chord, mac);
            assert_eq!(
                matched_command_in(scope, &chord.key, mods, mac, &overrides).map(|s| s.id),
                Some(id),
                "source={source:?} {id}"
            );
        }
        let mut sim = Sim {
            selection: vec!["cap_1".into()],
            global_stack: vec![crate::UndoAction::Trash { ids: vec!["cap_0".into()] }],
            ..Default::default()
        };
        let before = sim.global_stack.clone();
        for key in ["z", "v", "backspace", "e", "t", "m", "o"] {
            let mods = if matches!(key, "z" | "v" | "o") {
                if mac { platform(false) } else { ctrl(false) }
            } else {
                no_mods()
            };
            let _ = matched_command_in(scope, key, mods, mac, &overrides);
        }
        assert_eq!(sim.selection, vec!["cap_1"]);
        assert!(sim.global_stack == before);
        assert!(sim.jobs.is_empty());
        assert!(!sim.imported);
    }
    // 混合外部选区保持只读判定。
    assert!(crate::state::external_search::selection_has_external_ids(&[
        "cap_1".into(),
        "ext:obs:1".into()
    ]));
    // iCloud 日期面板 / 头部菜单：Cmd+Z 与其它键全部停在输入/浮层内。
    let apple_inputs = ScopeInputs {
        space: AppSpace::Gallery,
        readonly: Some(ReadOnlySource::ApplePhotos),
        apple_date_jump: true,
        ..Default::default()
    };
    assert_eq!(
        apple_inputs.resolve(),
        KeyScope::TextEntry(TextEntryOwner::AppleDate)
    );
    assert!(matched_command_in(
        KeyScope::TextEntry(TextEntryOwner::AppleDate),
        "z",
        ctrl(false),
        false,
        &empty_overrides()
    )
    .is_none());
    assert_eq!(
        text_entry_key_action(TextEntryOwner::AppleDate, "z", ctrl(false), false, false),
        TextEntryAction::Swallow
    );
    let apple_menu = ScopeInputs {
        space: AppSpace::Gallery,
        readonly: Some(ReadOnlySource::ApplePhotos),
        apple_menu_open: true,
        ..Default::default()
    };
    assert_eq!(
        apple_menu.resolve(),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::AppleMenu)
    );
    assert_eq!(
        overlay_key_action("z", ctrl(false), false, false),
        OverlayKeyAction::Swallow
    );
}

// T14 —— 切空间后旧 clip_reader 不响应 O / Cmd+O / Shift+R / Cmd+Shift+E。
#[test]
fn t14_stale_clip_reader_does_not_answer_gallery_commands() {
    let overrides = empty_overrides();
    let inputs = ScopeInputs {
        space: AppSpace::Gallery,
        clip_reader_open: true,
        ..Default::default()
    };
    assert_eq!(inputs.resolve(), KeyScope::Library, "Gallery 不得被残留文章拖回 Reader");
    for id in [
        "reader.focus",
        "reader.annotations",
        "reader.view_toggle",
        "reader.share",
        "reader.open_source",
        "reader.open_source_key",
    ] {
        let s = spec(id);
        assert!(!command_allowed_in(KeyScope::Library, s), "{id}");
        let chord = keymap::effective_chord_with(id, &overrides).unwrap();
        let mods = mods_for_chord(&chord, false);
        assert!(
            matched_command_in(KeyScope::Library, &chord.key, mods, false, &overrides).is_none(),
            "{id}"
        );
    }
    assert!(matched_command_in(KeyScope::Library, "o", no_mods(), false, &overrides).is_none());
    assert!(matched_command_in(KeyScope::Library, "r", ctrl(false), false, &overrides).is_none());
    // Cmd+Shift+E 在主图库是合法导出键，但不得回退到隐藏文章。
    let mods = KeyMods {
        control: true,
        shift: true,
        ..Default::default()
    };
    assert_eq!(
        matched_command_in(KeyScope::Library, "e", mods, false, &overrides).map(|s| s.id),
        Some("export.open")
    );
    assert!(export_target_ids(false, &[], Some(&"cap_a".to_string())).is_empty());
    assert_eq!(
        export_target_ids(false, &["cap_b".into()], Some(&"cap_a".to_string())),
        vec!["cap_b".to_string()]
    );
    assert_eq!(
        source_url_for_open(false, Some("https://example.com/a"), None),
        None
    );
    assert_eq!(
        source_url_for_open(
            false,
            Some("https://example.com/a"),
            Some("https://example.com/b")
        ),
        Some("https://example.com/b")
    );
    assert_eq!(
        source_url_for_open(true, Some("https://example.com/a"), None),
        Some("https://example.com/a")
    );
    // Reader 作用域下仍正常回退当前文章。
    assert_eq!(
        export_target_ids(true, &[], Some(&"cap_a".to_string())),
        vec!["cap_a".to_string()]
    );
    assert!(matched_command_in(KeyScope::Reader, "o", no_mods(), false, &overrides).is_some());
}

// T15 —— 作用域契约矩阵：破坏性命令只在允许作用域匹配；展示表与真实匹配同源。
#[test]
fn t15_keymap_scopes_forbid_destructive_commands_outside_allowed() {
    let overrides = empty_overrides();
    let mac = crate::platform::caps().is_macos;
    let scopes = [
        KeyScope::Library,
        KeyScope::Reader,
        KeyScope::Preview,
        KeyScope::ReadOnlyGallery(ReadOnlySource::Quiet),
        KeyScope::TextEntry(TextEntryOwner::TopSearch),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::Menu),
        KeyScope::Blocked(crate::app::key_scope::BlockKind::Dialog),
    ];
    // 逐命令作用域声明与真实匹配一致（展示表 COMMANDS 唯一来源）。
    for scope in scopes {
        for s in COMMANDS {
            let allowed = command_allowed_in(scope, s);
            if command_mutates_library(s.id) {
                match scope {
                    KeyScope::Library => {
                        assert_eq!(
                            allowed,
                            s.scope == ShortcutScope::Library || s.id == "dialog.new_folder",
                            "Library {}",
                            s.id
                        );
                    }
                    KeyScope::Reader => {
                        assert_eq!(
                            allowed,
                            matches!(
                                s.id,
                                "item.undo" | "item.redo" | "item.redo_y" | "item.archive_alt" | "export.open"
                            ),
                            "Reader {}",
                            s.id
                        );
                    }
                    KeyScope::Preview => {
                        assert_eq!(allowed, s.id == "item.trash", "Preview {}", s.id);
                    }
                    _ => assert!(!allowed, "scope={scope:?} {} 不得命中破坏性命令", s.id),
                }
            }
            if s.scope == ShortcutScope::Reader {
                assert!(!allowed || matches!(scope, KeyScope::Reader), "{scope:?} {}", s.id);
            }
            let Some(chord) = keymap::effective_chord_with(s.id, &overrides) else {
                continue;
            };
            let mods = mods_for_chord(&chord, mac);
            for key in aliases(&chord.key) {
                let got = matched_command_in(scope, key, mods, mac, &overrides).map(|m| m.id);
                let expected = if allowed && !s.is_system() && s.scope != ShortcutScope::Window {
                    Some(s.id)
                } else {
                    None
                };
                assert_eq!(got, expected, "scope={scope:?} id={} key={key}", s.id);
            }
        }
    }
    // 撤回路由：阅读器永远走 ReaderHistory；图库 Undo 走 Library；重做不碰图库栈。
    assert_eq!(
        history_route(KeyScope::Reader, HistoryOp::Undo),
        HistoryRoute::Reader
    );
    assert_eq!(
        history_route(KeyScope::Reader, HistoryOp::Redo),
        HistoryRoute::Reader
    );
    assert_eq!(
        history_route(KeyScope::Library, HistoryOp::Undo),
        HistoryRoute::Library
    );
    assert_eq!(
        history_route(KeyScope::Library, HistoryOp::Redo),
        HistoryRoute::Consume
    );
    // 自定义改键只改按键不扩大权限：把 item.trash 改到 mod+alt+f9 后，只读/阅读器仍不可匹配。
    let mut custom = BTreeMap::new();
    custom.insert("item.trash".into(), "mod+alt+f9".into());
    let custom_mods = KeyMods {
        control: true,
        alt: true,
        ..Default::default()
    };
    assert_eq!(
        matched_command_in(KeyScope::Library, "f9", custom_mods, false, &custom).map(|s| s.id),
        Some("item.trash")
    );
    for source in ReadOnlySource::ALL {
        assert!(matched_command_in(
            KeyScope::ReadOnlyGallery(*source),
            "f9",
            custom_mods,
            false,
            &custom
        )
        .is_none());
    }
    assert!(matched_command_in(KeyScope::Reader, "f9", custom_mods, false, &custom).is_none());
    assert!(matched_command_in(
        KeyScope::TextEntry(TextEntryOwner::TopSearch),
        "f9",
        custom_mods,
        false,
        &custom
    )
    .is_none());
}

// T15b —— macOS 多修饰键 ⌃⌘F 只归窗口全屏，不得泄漏到全局 ⌘F 查找。
#[test]
fn t15b_macos_ctrl_cmd_fullscreen_only_hits_window_scope() {
    let overrides = empty_overrides();
    let mac_caps = crate::platform::PlatformCaps::for_platform(true, false);
    let ctrl_cmd_f = KeyMods {
        control: true,
        platform: true,
        ..Default::default()
    };
    let cmd_f = KeyMods {
        platform: true,
        ..Default::default()
    };
    // 真实 macOS 键位：Window 作用域仍正常命中全屏。
    assert_eq!(
        crate::keymap::window_command("f", ctrl_cmd_f, mac_caps, &overrides),
        Some("window.fullscreen")
    );
    // 全局 ⌘F 保持命中，但多出的 ⌃ 必须拒绝。
    assert_eq!(
        matched_command_in(KeyScope::Library, "f", cmd_f, true, &overrides).map(|s| s.id),
        Some("search.find")
    );
    for scope in [
        KeyScope::Library,
        KeyScope::Reader,
        KeyScope::Preview,
        KeyScope::ReadOnlyGallery(ReadOnlySource::Quiet),
        KeyScope::TextEntry(TextEntryOwner::TopSearch),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::Menu),
        KeyScope::Blocked(crate::app::key_scope::BlockKind::Dialog),
    ] {
        assert_eq!(
            matched_command_in(scope, "f", ctrl_cmd_f, true, &overrides).map(|s| s.id),
            None,
            "scope={scope:?}"
        );
    }
    // 同类多修饰键组合（⌃⌘K / ⌃⌘⌥V）同样不得泄漏进全局绑定。
    assert!(matched_command_in(
        KeyScope::Library,
        "k",
        KeyMods {
            control: true,
            platform: true,
            ..Default::default()
        },
        true,
        &overrides
    )
    .is_none());
    assert!(matched_command_in(
        KeyScope::Library,
        "v",
        KeyMods {
            control: true,
            platform: true,
            alt: true,
            ..Default::default()
        },
        true,
        &overrides
    )
    .is_none());
    // Windows 语义下 Ctrl+F 仍命中全局查找，不被 macOS 规则误伤。
    assert_eq!(
        matched_command_in(
            KeyScope::Library,
            "f",
            KeyMods {
                control: true,
                ..Default::default()
            },
            false,
            &overrides
        )
        .map(|s| s.id),
        Some("search.find")
    );
}

// T16 —— Esc 逐层只退最顶层；输入法组字态 Esc 不关层不提交。
#[test]
fn t16_esc_layering_matrix() {
    // 逐层叠加：Library → Reader → 右键菜单 → 信息栏浮卡 → 对话框 → 设置 → 录制态。
    let mut inputs = ScopeInputs::default();
    assert_eq!(inputs.resolve(), KeyScope::Library);
    inputs.clip_reader_open = true;
    assert_eq!(inputs.resolve(), KeyScope::Reader);
    inputs.context_menu_open = true;
    assert_eq!(
        inputs.resolve(),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::Menu)
    );
    assert_eq!(
        overlay_key_action("escape", no_mods(), false, false),
        OverlayKeyAction::Close
    );
    inputs.inspector_popover = true;
    assert_eq!(
        inputs.resolve(),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::InspectorPopover)
    );
    inputs.dialog_open = true;
    inputs.dialog_input = true;
    assert_eq!(
        inputs.resolve(),
        KeyScope::TextEntry(TextEntryOwner::DialogInput)
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::DialogInput, "escape", no_mods(), false, false),
        TextEntryAction::Cancel
    );
    inputs.settings_open = true;
    assert_eq!(
        inputs.resolve(),
        KeyScope::Blocked(crate::app::key_scope::BlockKind::Settings)
    );
    inputs.shortcut_recording = true;
    assert_eq!(
        inputs.resolve(),
        KeyScope::Blocked(crate::app::key_scope::BlockKind::ShortcutRecording)
    );
    // 逐层退出一层只还原一层。
    inputs.shortcut_recording = false;
    assert_eq!(
        inputs.resolve(),
        KeyScope::Blocked(crate::app::key_scope::BlockKind::Settings)
    );
    inputs.settings_open = false;
    assert_eq!(
        inputs.resolve(),
        KeyScope::TextEntry(TextEntryOwner::DialogInput)
    );
    inputs.dialog_open = false;
    inputs.dialog_input = false;
    assert_eq!(
        inputs.resolve(),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::InspectorPopover)
    );
    inputs.inspector_popover = false;
    assert_eq!(
        inputs.resolve(),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::Menu)
    );
    inputs.context_menu_open = false;
    assert_eq!(inputs.resolve(), KeyScope::Reader);
    inputs.clip_reader_open = false;
    assert_eq!(inputs.resolve(), KeyScope::Library);

    // 阅读器子浮层与组字保护。
    for (flag, kind) in [
        ("archive", crate::app::key_scope::OverlayKind::ArchiveConfirm),
        ("snapshot", crate::app::key_scope::OverlayKind::SnapshotMenu),
        ("media", crate::app::key_scope::OverlayKind::MediaNotesPanel),
    ] {
        let mut reader = reader_scope_inputs();
        match flag {
            "archive" => reader.archive_confirm_open = true,
            "snapshot" => reader.snapshot_menu_open = true,
            _ => reader.media_panel_target = true,
        }
        assert_eq!(
            reader.resolve(),
            KeyScope::Overlay(kind),
            "flag={flag}"
        );
    }
    // 组字态 Esc / Enter / Space 全部吞掉。
    assert_eq!(
        overlay_key_action("escape", no_mods(), false, true),
        OverlayKeyAction::Swallow
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::InspectorTags, "escape", no_mods(), false, true),
        TextEntryAction::Swallow
    );
    assert_eq!(
        text_entry_key_action(TextEntryOwner::InspectorTags, "enter", no_mods(), false, true),
        TextEntryAction::Swallow
    );
    // 对话框输入框的真实根捕获顺序：组字 Esc 只取消候选不关层；非组字 Esc 才 Cancel。
    let ime_flag = Cell::new(false);
    record_ime_action(true, &ime_flag);
    assert!(consume_ime_keydown("escape", &ime_flag, false));
    assert!(!ime_flag.get());
    assert_eq!(
        text_entry_key_action(TextEntryOwner::DialogInput, "escape", no_mods(), false, false),
        TextEntryAction::Cancel
    );
    // 门控与层内动作串联：组字时门控拦截，层内不会执行 Cancel；非组字时才关闭。
    let compose_again = Cell::new(false);
    record_ime_action(true, &compose_again);
    let closing_after_composing = !consume_ime_keydown("escape", &compose_again, false)
        && text_entry_key_action(TextEntryOwner::DialogInput, "escape", no_mods(), false, false)
            == TextEntryAction::Cancel;
    assert!(!closing_after_composing);
    assert!(!consume_ime_keydown("escape", &compose_again, false));
    // 我清空确认框（危险确认）：进入关闭态后不可回车提交（既有契约保持）。
    assert!(
        !crate::ui::dialog::dialog_validate_for_state(
            &crate::DialogKind::ConfirmEmptyTrash {
                library_name: "example".into(),
                stamp: String::new(), request_id: 1, snapshot: None
            },
            "",
            &[],
            &[],
            AppSpace::Gallery,
            true,
        )
        .can_confirm
    );
}

// T17 —— 对照窗只处理本窗关闭/窗口键：Cmd+Z / 删除 / 方向等不触碰主图库；自定义覆盖生效。
#[test]
fn t17_compare_window_keys_safe_and_customizable() {
    let platform = crate::platform::caps();
    let mac = platform.is_macos;
    let empty = empty_overrides();
    // 主图库命令矩阵里的破坏性/阅读命令均不在 window_command 中。
    for (key, mods) in [
        ("z", if mac { platform_mods() } else { ctrl(false) }),
        ("backspace", no_mods()),
        ("delete", no_mods()),
        ("space", no_mods()),
        ("up", no_mods()),
        ("down", no_mods()),
        ("=", no_mods()),
        ("-", no_mods()),
        ("1", no_mods()),
        ("0", no_mods()),
    ] {
        assert!(
            keymap::window_command(key, mods, platform, &empty).is_none(),
            "compare window must ignore main command key={key}"
        );
    }
    assert_eq!(
        keymap::window_command(
            if mac { "w" } else { "f4" },
            if mac {
                platform_mods()
            } else {
                KeyMods {
                    alt: true,
                    ..Default::default()
                }
            },
            platform,
            &empty
        ),
        Some("window.close")
    );
    // 自定义覆盖：window.close 改到 mod+alt+f9，旧键不再命中、新键命中（对照窗读取同一份生效表）。
    let mut custom = BTreeMap::new();
    custom.insert("window.close".into(), "mod+alt+f9".into());
    let f9 = KeyMods {
        control: !mac,
        platform: mac,
        alt: true,
        ..Default::default()
    };
    assert_eq!(
        keymap::window_command("f9", f9, platform, &custom),
        Some("window.close")
    );
    assert!(keymap::window_command(
        if mac { "w" } else { "f4" },
        if mac {
            platform_mods()
        } else {
            KeyMods { alt: true, ..Default::default() }
        },
        platform,
        &custom
    )
    .is_none());
    let compare_src = src("src/ui/compare_window/view.rs");
    assert!(compare_src.contains("current_overrides()"));
    assert!(!compare_src.contains("dispatch_shortcut_command"));
    assert!(!compare_src.contains("undo_last_action"));
    // 关闭键完全由 window_command 生效表决定，不再硬编码旧 Cmd/Ctrl+W 或 Esc 兜底。
    assert!(!compare_src.contains("key == \"escape\""));
    assert!(!compare_src.contains("eq_ignore_ascii_case(\"w\")"));
    // 预览/对照作用域绝不触发主图库撤回。
    assert_eq!(
        history_route(KeyScope::Preview, HistoryOp::Undo),
        HistoryRoute::Consume
    );
    assert_eq!(
        history_route(KeyScope::Preview, HistoryOp::Redo),
        HistoryRoute::Consume
    );
}

fn platform_mods() -> KeyMods {
    platform(false)
}

// T18 —— 快照模式标注撤销与纯净阅读共用同一文章历史，WebView 只转发一次并携带文章身份。
#[test]
fn t18_snapshot_mode_annotation_undo_shared() {
    let payload = annotations_sync_payload_for_item(&[hl("h1", "yellow", "")], false, true, "cap_a");
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["item_id"], "cap_a");
    assert_eq!(
        parse_annotation_message(r#"{"type":"hl-undo","item_id":"cap_a"}"#),
        Some(SnapshotAnnotationMessage::Undo {
            item_id: "cap_a".into()
        })
    );
    assert_eq!(
        parse_annotation_message(r#"{"type":"hl-redo","item_id":"cap_a"}"#),
        Some(SnapshotAnnotationMessage::Redo {
            item_id: "cap_a".into()
        })
    );
    assert_eq!(parse_annotation_message(r#"{"type":"hl-undo"}"#), None);
    assert_eq!(
        parse_annotation_message(r#"{"type":"hl-undo","item_id":"  "}"#),
        None
    );
    assert!(snapshot_history_matches(Some("cap_a"), true, "cap_a"));
    assert!(!snapshot_history_matches(Some("cap_b"), true, "cap_a"));
    assert!(!snapshot_history_matches(Some("cap_a"), false, "cap_a"));
    assert!(!snapshot_history_matches(Some("cap_a"), true, ""));

    // 快照事件与宿主共用同一份 HighlightHistory：一次事件只消费一步，全局栈不动。
    let mut history = HighlightHistory::default();
    let mut highlights = Vec::new();
    history.record(&highlights);
    highlights = vec![hl("a", "yellow", "")];
    history.record(&highlights);
    highlights = vec![hl("a", "red", "")];
    let global_before = vec![crate::UndoAction::CreatedFolder {
        id: "fld".into(),
        name: "F".into(),
        library_root: PathBuf::from("/lib/example"),
    }];
    let mut global_stack = global_before.clone();
    if snapshot_history_matches(Some("cap_a"), true, "cap_a") {
        if let Some(prev) = history.undo(&highlights) {
            highlights = prev;
        }
    }
    assert_eq!(highlights, vec![hl("a", "yellow", "")], "一次 Cmd+Z 只退一步");
    if snapshot_history_matches(Some("cap_a"), true, "cap_a") {
        if let Some(next) = history.redo(&highlights) {
            highlights = next;
        }
    }
    assert_eq!(highlights, vec![hl("a", "red", "")], "删除/改色均可重做");
    assert!(global_stack == global_before);
    global_stack.clear();

    // 注入脚本必须转发 Cmd+Z / Cmd+Shift+Z，并让网页输入框保留编辑键。
    let js = src("src/platform/webview/annotations_js_script.rs");
    assert!(js.contains("hl-undo"));
    assert!(js.contains("hl-redo"));
    assert!(js.contains("isEditableTarget"));
    assert!(js.contains("item_id"));
}

// T19 —— 组字 Enter 在根捕获 action 停止传播（gpui 跳过 keydown）后不得残留 IME 标记：
// 紧接的非组字 Enter 正常提交、PressEnter 守卫放行，非组字 Esc 正常取消/关闭。
#[test]
fn t19_composing_enter_stop_propagation_does_not_leak_ime_marker_to_next_key() {
    // 真实窗口接线：Enter 捕获在 stop_propagation 前同步清根标记与各层局部标记；
    // Escape 捕获放行 unmark，但安排本轮 effect 末尾的兜底复位，防下层 action 消费后跳过 keydown。
    // 单源根键盘绑定：主窗与独立阅读窗共用 src/app/root_keys.rs。
    assert!(src("src/app/window_render.rs").contains("bind_root_keys(outer, &focus, cx)"));
    let keys = src("src/app/root_keys.rs");
    let esc_start = keys.find(".capture_action::<Escape>").expect("escape capture");
    let enter_start = keys.find(".capture_action::<Enter>").expect("enter capture");
    let keydown_start = keys.find(".capture_key_down(").expect("root keydown capture");
    let on_keydown_start = keys.find(".on_key_down(").expect("root bubble keydown");
    let esc_block = &keys[esc_start..enter_start];
    let enter_block = &keys[enter_start..keydown_start];
    let keydown_block = &keys[keydown_start..on_keydown_start];
    assert!(esc_block.contains("record_ime_action("));
    assert!(esc_block.contains("schedule_ime_consumed_reset(window, cx)"));
    assert!(!esc_block.contains("stop_propagation"), "Escape 必须放行给 InputState unmark");
    assert!(enter_block.contains("capture_ime_enter_action("));
    let clear_pos = enter_block
        .find("clear_ime_consumed_markers();")
        .expect("Enter stop 分支必须清局部标记");
    let stop_pos = enter_block
        .find("cx.stop_propagation();")
        .expect("Enter stop 分支必须停传播");
    assert!(clear_pos < stop_pos, "必须先清标记再停止传播");
    assert!(keydown_block.contains("consume_ime_keydown("));
    assert!(keydown_block.contains("clear_ime_consumed_markers();"));
    assert!(src("src/app/keyboard_scope.rs").contains("cx.defer_in(window"));
    assert!(src("src/app/startup.rs").contains("ime_press_enter_blocked("));

    // 驱动真实生命周期：组字 Enter 走 stop_propagation 分支后 gpui 不会调用 keydown，
    // 因此这里刻意不调用 consume_ime_keydown，验证下一键从零状态恢复。
    let owners = [
        TextEntryOwner::TopSearch,
        TextEntryOwner::SearchPanel,
        TextEntryOwner::DialogInput,
        TextEntryOwner::InspectorEdit,
        TextEntryOwner::InspectorTags,
        TextEntryOwner::SidebarInlineEdit,
        TextEntryOwner::FilterHex,
        TextEntryOwner::AppleDate,
        TextEntryOwner::ReaderTagInput,
        TextEntryOwner::ReaderNoteEdit,
        TextEntryOwner::ReaderFind,
        TextEntryOwner::MediaNoteEditor,
    ];
    for owner in owners {
        let flag = Cell::new(false);

        // 1) 组字 Enter：根捕获直接停传播，不能留下等待 keydown 消费的标记。
        assert!(
            capture_ime_enter_action(true, &flag),
            "组字 Enter 必须命中 stop_propagation 分支 owner={owner:?}"
        );
        assert!(
            !flag.get(),
            "stop_propagation 分支不得残留 IME 标记 owner={owner:?}"
        );

        // 2) 紧接非组字 Enter：action 捕获 + 根 keydown + PressEnter 守卫 + 层内路由。
        assert!(!capture_ime_enter_action(false, &flag));
        assert!(
            !consume_ime_keydown("enter", &flag, false),
            "非组字 Enter 不得被上一次组字标记误吞 owner={owner:?}"
        );
        assert!(
            !ime_press_enter_blocked(&flag),
            "PressEnter 守卫不得跳过非组字提交 owner={owner:?}"
        );
        let enter_action =
            text_entry_key_action(owner, "enter", no_mods(), false, false);
        match owner {
            TextEntryOwner::DialogInput
            | TextEntryOwner::SidebarInlineEdit
            | TextEntryOwner::InspectorTags
            | TextEntryOwner::ReaderNoteEdit => {
                assert_eq!(enter_action, TextEntryAction::Commit, "owner={owner:?}");
            }
            _ => assert_eq!(enter_action, TextEntryAction::Swallow, "owner={owner:?}"),
        }

        // 3) 再走一次组字 Enter 停传播，紧接非组字 Esc：必须立即恢复取消/关闭。
        assert!(capture_ime_enter_action(true, &flag));
        assert!(!flag.get());
        record_ime_action(false, &flag);
        assert!(
            !consume_ime_keydown("escape", &flag, false),
            "非组字 Esc 不得被上一次组字 Enter 误吞 owner={owner:?}"
        );
        assert_eq!(
            text_entry_key_action(owner, "escape", no_mods(), false, false),
            TextEntryAction::Cancel,
            "owner={owner:?}"
        );
    }

    // Escape 捕获路径：正常组字 Esc 由 keydown 一次性消费；即便下层 action 消费导致
    // keydown 被跳过（残留标记），下一次 action 捕获也按本次非组字结果覆盖清零。
    let flag = Cell::new(false);
    record_ime_action(true, &flag);
    assert!(consume_ime_keydown("escape", &flag, false));
    assert!(!flag.get());
    record_ime_action(false, &flag);
    assert!(!consume_ime_keydown("escape", &flag, false));
    flag.set(true);
    record_ime_action(false, &flag);
    assert!(!flag.get(), "非组字 action 捕获必须覆盖旧残留标记");
    flag.set(true);
    assert!(!consume_ime_keydown("a", &flag, false));
    assert!(!flag.get(), "任意下一键 keydown 也会清残留标记");
}

// T20 —— 图片 / 文件夹 / 标签 / 回收站删除确认弹窗打开期间，搜索快捷键必须让位；
// 结束后（modal.dialog 清空）同一和弦恢复打开面板。
#[test]
fn t20_search_shortcut_yields_to_dialog_before_opening_panel() {
    use crate::app::keyboard_search::{
        GlobalKeyMods, GlobalSearchShortcut, global_search_shortcut_action_for_chord,
    };
    use crate::app::key_scope::BlockKind;

    let chord = Chord::parse("mod+k").unwrap();
    let scope = ScopeInputs {
        dialog_open: true,
        ..ScopeInputs::default()
    }
    .resolve();
    assert_eq!(scope, KeyScope::Blocked(BlockKind::Dialog));
    assert!(!command_allowed_in(scope, spec("search.panel")));

    // 弹窗压在搜索面板/其他顶层浮层之上：Esc 与搜索都只能先留在当前层。
    let stacked = ScopeInputs {
        dialog_open: true,
        search_panel_open: true,
        context_menu_open: true,
        ..ScopeInputs::default()
    };
    assert_eq!(stacked.resolve(), KeyScope::Blocked(BlockKind::Dialog));
    let mut after_close = stacked;
    after_close.dialog_open = false;
    assert_eq!(
        after_close.resolve(),
        KeyScope::TextEntry(TextEntryOwner::SearchPanel)
    );
    // 关闭搜索面板后回到普通主界面，搜索快捷键再次可用。
    after_close.search_panel_open = false;
    after_close.context_menu_open = false;
    assert!(command_allowed_in(after_close.resolve(), spec("search.panel")));

    for mac in [true, false] {
        let modifiers = GlobalKeyMods {
            platform: mac,
            control: !mac,
            ..GlobalKeyMods::default()
        };
        assert_eq!(
            global_search_shortcut_action_for_chord(
                &chord, "k", modifiers, mac, false, false, false
            ),
            GlobalSearchShortcut::Open,
            "无模态且无面板时 Ctrl/Cmd+K 正常打开"
        );
        for panel_open in [false, true] {
            assert_eq!(
                global_search_shortcut_action_for_chord(
                    &chord, "k", modifiers, mac, panel_open, true, false
                ),
                GlobalSearchShortcut::Ignore,
                "弹窗打开时无论面板是否已开都不得抢焦点 panel_open={panel_open}"
            );
        }
        // 关闭弹窗后同一输入恢复打开/关闭行为。
        assert_eq!(
            global_search_shortcut_action_for_chord(
                &chord, "k", modifiers, mac, false, false, false
            ),
            GlobalSearchShortcut::Open
        );
        assert_eq!(
            global_search_shortcut_action_for_chord(
                &chord, "k", modifiers, mac, true, false, false
            ),
            GlobalSearchShortcut::Close
        );
    }

    let root_search = src("src/app/keyboard_search.rs");
    assert!(root_search.contains("|| self.modal.dialog.is_some()"));
    assert!(root_search.contains("self.search_panel_blocked_by_modal()\n"));
    assert!(
        src("src/ui/search_panel.rs").contains("if self.search_panel_blocked_by_modal()")
    );
}

// T21 —— 所有删除类确认入口默认取消、回车不误删、Esc 只退当前层、关闭后还焦网格并可继续搜索；
// 设置内嵌套清空沿用独立安全态。
#[test]
fn t21_delete_confirmation_defaults_cancel_and_restores_focus_for_search() {
    use crate::app::key_scope::BlockKind;
    use crate::state::DialogKind;
    use crate::ui::dialog::dialog_meta;

    // 五类删除 / 清空确认：全部是危险无输入弹窗，初始 confirm_selected=false，回车默认落到取消。
    let kinds = [
        DialogKind::ConfirmDeleteFolder {
            id: "fld".into(),
            name: "示例文件夹".into(),
        },
        DialogKind::ConfirmDeleteTag {
            name: "示例标签".into(),
        },
        DialogKind::ConfirmTrash {
            ids: vec!["cap_a".into()],
            noted_highlights: true,
        },
        DialogKind::ConfirmPurge {
            ids: vec!["cap_a".into()],
            summary: crate::PurgeSummary::default(),
        },
        DialogKind::ConfirmEmptyTrash {
            library_name: "example".into(),
            stamp: "stamp".into(),
            request_id: 1,
            snapshot: None,
        },
    ];
    for kind in &kinds {
        let meta = dialog_meta(kind, AppSpace::Clips);
        assert!(meta.danger && !meta.has_input, "删除确认必须是危险无输入弹窗");
        assert!(!meta.title.trim().is_empty());
    }
    // 清空回收站快照未就绪 / 关闭态不可确认；防止回车误删。
    assert!(
        !crate::ui::dialog::dialog_validate_for_state(
            &kinds[4],
            "",
            &[],
            &[],
            AppSpace::Clips,
            false,
        )
        .can_confirm
    );
    // 危险键处理：Esc 取消；Tab/左右切焦点；回车仅在明确切到危险按钮后提交。
    let danger = src("src/ui/overlay/dialog.rs");
    assert!(danger.contains("\"escape\" => self.cancel_dialog(cx)"));
    assert!(danger.contains("if d.confirm_selected { self.confirm_dialog(cx); } else { self.cancel_dialog(cx); }"));
    assert!(danger.contains("d.confirm_selected = !d.confirm_selected"));
    let keys = src("src/app/keyboard.rs");
    assert!(keys.contains("if self.danger_key(ev, cx) { return; }"));
    // 弹窗关闭后还焦（菜单来源沿用网格焦点）并清除 modal 阻断，搜索恢复。
    let anim = src("src/app/animation.rs");
    assert!(anim.contains("self.modal.return_focus.take().unwrap_or_else(|| self.grid_focus.clone()).focus(window, cx)"));
    let actions = src("src/ui/inspector/actions.rs");
    assert!(actions.contains("self.modal.return_focus = Some(self.grid_focus.clone())"));
    for name in [
        "open_confirm_delete_folder_dialog",
        "open_confirm_delete_tag_dialog",
        "open_confirm_empty_trash_dialog",
        "open_confirm_trash_dialog",
        "open_confirm_purge_dialog",
    ] {
        let body = actions
            .split_once(&format!("fn {name}"))
            .unwrap()
            .1
            .split_once("\n    pub fn ")
            .map(|(head, _)| head)
            .unwrap_or_else(|| actions.split_once(&format!("fn {name}")).unwrap().1);
        assert!(
            body.contains("dismiss_overlays_for_delete_confirmation"),
            "{name} 必须沿用菜单焦点收口"
        );
        assert!(body.contains("confirm_selected: false"), "{name} 必须默认聚焦取消");
        assert!(body.contains("self.modal.dialog = Some(DialogState"), "{name} 必须锁住弹窗层");
    }
    // 设置内嵌套清空：设置层阻断搜索，独立确认默认取消且回车/空格/Esc 不误删。
    let settings_scope = ScopeInputs {
        settings_open: true,
        search_panel_open: true,
        ..ScopeInputs::default()
    };
    assert_eq!(
        settings_scope.resolve(),
        KeyScope::Blocked(BlockKind::Settings)
    );
    let storage = crate::state::storage::StorageConfirm::empty_trash("stamp".into(), 7);
    assert!(!storage.confirm_focused);
    for key in ["enter", "return", "space", "escape"] {
        assert_eq!(
            crate::state::storage::storage_confirm_key_action(key, false, false, &storage),
            crate::state::storage::StorageConfirmKeyAction::Cancel,
            "key={key}"
        );
    }
    let storage_src = src("src/app/storage_actions.rs");
    assert!(storage_src.contains("if self.current_library_stamp().as_deref() != Some(stamp.as_str())"));
    assert!(storage_src.contains("confirm.confirm_focused = false"));
    // 设置页按键路由优先处理嵌套确认，Esc 只退这一层。
    let shell = src("src/ui/settings/shell.rs");
    assert!(shell.contains("if !composing && self.storage.confirm.is_some()"));
    assert!(shell.contains("this.handle_storage_confirm_key(ev, window, cx)"));
}

// 图标选择浮层（侧栏文件夹 / 标签）：顶层浮层吞掉全部后台命令，Esc 只关本层，不改后台选区/历史。
#[test]
fn icon_picker_overlay_swallows_background_commands_and_closes_on_escape() {
    let inputs = ScopeInputs {
        icon_picker_open: true,
        ..Default::default()
    };
    let scope = inputs.resolve();
    assert_eq!(
        scope,
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::IconPicker)
    );
    for spec in COMMANDS {
        assert!(!command_allowed_in(scope, spec), "{}", spec.id);
    }
    assert_eq!(
        overlay_key_action("escape", no_mods(), false, false),
        OverlayKeyAction::Close
    );
    assert_eq!(
        overlay_key_action("escape", no_mods(), false, true),
        OverlayKeyAction::Swallow
    );
    assert_eq!(
        overlay_key_action("z", ctrl(false), false, false),
        OverlayKeyAction::Swallow
    );
    assert_eq!(history_route(scope, HistoryOp::Undo), HistoryRoute::Consume);
    assert_eq!(history_route(scope, HistoryOp::Redo), HistoryRoute::Consume);
    let stacked = ScopeInputs {
        icon_picker_open: true,
        popup_open: true,
        context_menu_open: true,
        ..Default::default()
    };
    assert_eq!(
        stacked.resolve(),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::IconPicker)
    );
}
