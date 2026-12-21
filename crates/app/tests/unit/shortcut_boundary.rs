//! 只覆盖已有的分派边界。后续接入 KeyScope 时沿用同一事件表检查实际任务与选区。
use super::{
    GlobalKeyMods, GlobalSearchShortcut, SearchShortcutView, apply_quiet_picker_key,
    global_search_shortcut_for_view,
};
use crate::app::keyboard_search::global_search_shortcut_action_for_chord;
use crate::app::shortcut_actions::{ReaderOverlayAction, reader_overlay_action};
use crate::keymap::{
    COMMANDS, KeyMods, ShortcutScope, effective_chord_with, matched_command, window_command,
};
use crate::state::external_search::selection_has_external_ids;
use crate::ui::{dialog::dialog_validate_for_state, reader_pane::HighlightHistory};
use crate::{AppSpace, DialogKind};
use std::collections::BTreeMap;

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

#[test]
fn command_matrix() {
    let mac = crate::platform::caps().is_macos;
    for spec in COMMANDS {
        for custom in [false, true] {
            if custom && !spec.editable {
                continue;
            }
            let mut overrides = BTreeMap::new();
            if custom {
                overrides.insert(spec.id.to_owned(), "mod+alt+f9".to_owned());
            }
            let Some(chord) = effective_chord_with(spec.id, &overrides) else {
                assert!(!custom && (spec.default_chord.is_empty() || spec.id == "window.minimize"));
                continue;
            };
            let mods = KeyMods {
                control: chord.ctrl || (!mac && chord.mod_key),
                platform: mac && chord.mod_key,
                alt: chord.alt,
                shift: chord.shift,
            };
            let search = effective_chord_with("search.panel", &overrides).unwrap();
            for key in aliases(&chord.key) {
                let matched = if spec.scope == ShortcutScope::Window {
                    window_command(key, mods, crate::platform::caps(), &overrides)
                } else {
                    matched_command(key, mods, mac, &overrides).map(|s| s.id)
                };
                assert_eq!(
                    matched,
                    (!spec.is_system()).then_some(spec.id),
                    "{key} {custom}"
                );
                for (mut quiet, mut obsidian) in [(true, false), (false, true)] {
                    assert!(
                        apply_quiet_picker_key(&mut quiet, &mut obsidian, key),
                        "{}",
                        spec.id
                    );
                    assert_eq!(quiet || obsidian, key != "escape");
                }
                let expected = match (key, spec.id) {
                    ("escape", _) => Some(ReaderOverlayAction::Close),
                    (_, "item.copy") => Some(ReaderOverlayAction::Copy),
                    _ => None,
                };
                assert_eq!(
                    reader_overlay_action(key, mods, mac, &overrides),
                    expected,
                    "{}",
                    spec.id
                );
                let global = GlobalKeyMods {
                    control: mods.control,
                    platform: mods.platform,
                    alt: mods.alt,
                    shift: mods.shift,
                };
                for (settings, ime) in [(false, true), (true, false), (false, false)] {
                    let action = global_search_shortcut_action_for_chord(
                        &search, key, global, mac, false, settings, ime,
                    );
                    let opens = spec.id == "search.panel" && !settings && !ime;
                    assert_eq!(
                        action,
                        if opens {
                            GlobalSearchShortcut::Open
                        } else {
                            GlobalSearchShortcut::Ignore
                        },
                        "{}",
                        spec.id
                    );
                }
            }
        }
    }
}

#[test]
fn no_focus_and_external_selection() {
    for (key, ime, expected) in [
        ("k", false, GlobalSearchShortcut::Open),
        ("k", true, GlobalSearchShortcut::Ignore),
        ("z", false, GlobalSearchShortcut::Ignore),
    ] {
        assert_eq!(
            global_search_shortcut_for_view(
                SearchShortcutView::StartupNoFocus,
                key,
                GlobalKeyMods {
                    control: true,
                    ..Default::default()
                },
                false,
                false,
                ime
            ),
            expected
        );
    }
    for (selection, blocked) in [
        (vec!["cap_1".into()], false),
        (vec!["ext:1".into()], true),
        (vec!["cap_1".into(), "ext:2".into()], true),
    ] {
        assert_eq!(selection_has_external_ids(&selection), blocked);
    }
}

#[test]
fn empty_reader_history() {
    let mut history = HighlightHistory::default();
    for id in ["item.undo", "item.redo", "item.redo_y"] {
        let result = if id == "item.undo" {
            history.undo(&[])
        } else {
            history.redo(&[])
        };
        assert!(
            result.is_none() && !history.can_undo() && !history.can_redo(),
            "{id}"
        );
    }
}

#[test]
fn closing_dialog_rejects_enter() {
    // 普通回车目前仍会确认。只锁定已进入关闭态时不可二次提交的守卫。
    for kind in [
        DialogKind::ConfirmDeleteTag {
            name: "example".into(),
        },
        DialogKind::ConfirmEmptyTrash {
            library_name: "example".into(),
            stamp: String::new(), request_id: 1, snapshot: None,
        },
    ] {
        for space in [AppSpace::Gallery, AppSpace::Clips] {
            assert!(!dialog_validate_for_state(&kind, "", &[], &[], space, true).can_confirm);
        }
    }
}
