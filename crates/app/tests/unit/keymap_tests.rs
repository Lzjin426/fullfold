use std::collections::{BTreeMap, HashMap, HashSet};

use crate::app::shortcut_actions::{reader_overlay_action, ReaderOverlayAction};
use crate::keymap::{
    apply_conflict_swap, effective_chord_with, find_conflict, find_command,
    filtered_rows, matched_command, reset_all_overrides, reset_override, sync_global_overrides,
    validate_recorded_chord, write_override, Chord, KeyMods, PendingConflict, COMMANDS, ShortcutGroupId,
};
use crate::platform::PlatformCaps;

fn mac() -> PlatformCaps {
    PlatformCaps::for_platform(true, false)
}
fn win() -> PlatformCaps {
    PlatformCaps::for_platform(false, true)
}
fn linux() -> PlatformCaps {
    PlatformCaps::for_platform(false, false)
}

#[::core::prelude::v1::test]
fn command_table_has_unique_ids_and_all_groups() {
    assert_eq!(ShortcutGroupId::ALL.len(), 4);
    let mut ids = HashSet::new();
    for spec in COMMANDS {
        assert!(!spec.id.is_empty());
        assert!(ids.insert(spec.id), "重复命令 id: {}", spec.id);
        assert!(
            Chord::parse(spec.default_chord).is_some() || spec.is_system() && spec.default_chord.is_empty(),
            "默认和弦非法: {} => {}",
            spec.id,
            spec.default_chord
        );
    }
    for &group in ShortcutGroupId::ALL {
        assert!(COMMANDS.iter().any(|spec| spec.group == group));
    }
}

#[::core::prelude::v1::test]
fn default_bindings_are_globally_unique() {
    let mut seen: HashMap<String, &str> = HashMap::new();
    for spec in COMMANDS {
        let Some(chord) = Chord::parse(spec.default_chord) else { continue; };
        let key = format!("{chord:?}");
        if let Some(prev) = seen.insert(key, spec.id) {
            panic!("默认快捷键重复: {} 与 {}", prev, spec.id);
        }
    }
}

#[::core::prelude::v1::test]
fn all_groups_and_commands_have_bilingual_translations_without_platform_symbols() {
    for &group in ShortcutGroupId::ALL {
        let zh = group.title_key();
        assert!(crate::i18n::has_key(zh), "缺少分组译文: {zh}");
        assert_ne!(crate::i18n::translate_for(crate::i18n::Lang::En, zh), zh);
    }
    for spec in COMMANDS {
        assert!(
            crate::i18n::has_key(spec.label),
            "快捷键命令缺少译文: {}",
            spec.label
        );
        assert_ne!(
            crate::i18n::translate_for(crate::i18n::Lang::En, spec.label),
            spec.label,
            "英文译文未生效: {}",
            spec.label
        );
        for sym in ['⇧', '⌘', '⌥', '⌦', '⌫', '↩'] {
            assert!(
                !spec.label.contains(sym),
                "文案不应硬编码平台键帽符号 `{sym}`: {}",
                spec.label
            );
        }
    }
}

#[::core::prelude::v1::test]
fn required_commands_exist_with_real_defaults() {
    let find = |id: &str| find_command(id).unwrap_or_else(|| panic!("缺少命令 {id}"));
    assert_eq!(find("search.panel").default_chord, "mod+k");
    assert_eq!(find("dialog.new_folder").default_chord, "mod+shift+n");
    assert_eq!(find("panel.sidebar").default_chord, "mod+\\");
    assert_eq!(find("space.clips").default_chord, "mod+1");
    assert_eq!(find("space.gallery").default_chord, "mod+2");
    assert_eq!(find("reader.view_toggle").default_chord, "shift+r");
    assert_eq!(find("reader.annotations").default_chord, "mod+shift+h");
    assert_eq!(find("export.open").default_chord, "mod+shift+e");
    assert_eq!(find("settings.open").default_chord, "mod+,");
    assert_eq!(find("gallery.actual").default_chord, "1");
    assert_eq!(find("gallery.fit").default_chord, "0");
    assert_eq!(find("item.select_all").default_chord, "mod+a");
    assert_eq!(find("item.copy").default_chord, "mod+c");
    assert_eq!(find("item.undo").default_chord, "mod+z");
    assert_eq!(find("item.trash").default_chord, "backspace");
    assert_eq!(find("global.capture").default_chord, "mod+alt+v");
}

#[::core::prelude::v1::test]
fn platform_keycaps_use_native_symbols_on_mac_and_standard_names_elsewhere() {
    let chord = Chord::parse("mod+shift+f").unwrap();
    assert_eq!(chord.keycaps(mac()), vec!["⇧", "⌘", "F"]);
    assert_eq!(chord.label(mac()), "⇧⌘F");
    assert_eq!(chord.keycaps(win()), vec!["Ctrl", "Shift", "F"]);
    assert_eq!(chord.label(win()), "Ctrl+Shift+F");
    assert_eq!(chord.label(linux()), "Ctrl+Shift+F");

    let alt_shift = Chord::parse("alt+shift+s").unwrap();
    assert_eq!(alt_shift.label(mac()), "⌥⇧S");
    assert_eq!(alt_shift.label(win()), "Alt+Shift+S");

    let paste = Chord::parse("mod+v").unwrap();
    assert_eq!(paste.label(mac()), "⌘V");
    assert_eq!(paste.label(win()), "Ctrl+V");

    let trash = Chord::parse("backspace").unwrap();
    assert_eq!(trash.keycaps(mac()), vec!["⌫"]);
    assert_eq!(trash.keycaps(win()), vec!["Backspace"]);
    assert_eq!(trash.keycaps(linux()), vec!["Backspace"]);

    let enter = Chord::parse("mod+enter").unwrap();
    assert_eq!(enter.keycaps(mac()), vec!["⌘", "↩"]);
    assert_eq!(enter.keycaps(win()), vec!["Ctrl", "Enter"]);

    let ctrl = Chord::parse("ctrl+alt+k").unwrap();
    assert_eq!(ctrl.keycaps(mac()), vec!["⌃", "⌥", "K"]);
    assert_eq!(ctrl.label(mac()), "⌃⌥K");
    assert_eq!(ctrl.label(win()), "Ctrl+Alt+K");

    // Windows / Linux 任何默认键帽都不得出现 macOS 专有符号或 Cmd/Ctrl 混写。
    for spec in COMMANDS {
        for platform in [win(), linux()] {
            let Some(chord) = Chord::parse(spec.default_chord) else { continue; };
            let joined: String = chord.keycaps(platform).concat();
            for sym in ['⌘', '⌥', '⇧', '⌃', '⌫', '↩'] {
                assert!(!joined.contains(sym), "{} 在 Windows 出现 {sym}", spec.id);
            }
            assert!(!joined.contains("Cmd/Ctrl"));
            assert!(!joined.contains("Del") || joined == "Del" || !joined.contains("⌫"));
        }
    }
    for spec in COMMANDS {
        let Some(chord) = Chord::parse(spec.default_chord) else { continue; };
        let joined: String = chord.keycaps(mac()).concat();
        assert!(!joined.contains("Ctrl"), "{} 在 macOS 出现 Ctrl", spec.id);
        assert!(!joined.contains("Shift"), "{} 在 macOS 出现 Shift", spec.id);
        assert!(!joined.contains("Alt"), "{} 在 macOS 出现 Alt", spec.id);
        assert!(!joined.contains("Cmd/Ctrl"));
    }
}

#[::core::prelude::v1::test]
fn chord_matching_handles_modifiers_aliases_and_variants() {
    let mod_k = Chord::parse("mod+k").unwrap();
    let mac_platform = KeyMods {
        platform: true,
        ..Default::default()
    };
    let mac_ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    let win_ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    assert!(mod_k.matches("k", mac_platform, true));
    assert!(mod_k.matches("K", mac_platform, true));
    assert!(!mod_k.matches("k", mac_ctrl, true), "macOS Ctrl 不应触发 ⌘");
    assert!(mod_k.matches("k", win_ctrl, false));
    assert!(!mod_k.matches("k", KeyMods::default(), false));

    let zoom_in = Chord::parse("mod+=").unwrap();
    assert!(zoom_in.matches("=", win_ctrl, false));
    assert!(zoom_in.matches("+", KeyMods { control: true, shift: true, ..Default::default() }, false));
    let zoom_out = Chord::parse("mod+-").unwrap();
    assert!(zoom_out.matches("-", win_ctrl, false));
    assert!(zoom_out.matches("_", KeyMods { control: true, shift: true, ..Default::default() }, false));

    let help = Chord::parse("shift+?").unwrap();
    assert!(help.matches("?", KeyMods { shift: true, ..Default::default() }, false));
    assert!(help.matches("?", KeyMods::default(), false));

    let trash = Chord::parse("backspace").unwrap();
    assert!(trash.matches("delete", KeyMods::default(), false));
    assert!(trash.matches("backspace", KeyMods::default(), true));
    assert!(!trash.matches("backspace", win_ctrl, false));
}

#[::core::prelude::v1::test]
fn chord_matching_rejects_undeclared_extra_modifiers_across_platforms() {
    let mac_cmd = KeyMods {
        platform: true,
        ..Default::default()
    };
    let mac_ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    let mac_cmd_ctrl = KeyMods {
        control: true,
        platform: true,
        ..Default::default()
    };
    let mac_cmd_alt = KeyMods {
        platform: true,
        alt: true,
        ..Default::default()
    };
    let mac_cmd_shift = KeyMods {
        platform: true,
        shift: true,
        ..Default::default()
    };

    let find = Chord::parse("mod+f").unwrap();
    assert!(find.matches("f", mac_cmd, true));
    assert!(!find.matches("f", mac_cmd_ctrl, true), "⌘F 不应被 ⌃⌘F 误触发");
    assert!(!find.matches("f", mac_cmd_alt, true));
    assert!(!find.matches("f", mac_cmd_shift, true));

    let fullscreen = Chord::parse("ctrl+mod+f").unwrap();
    assert!(fullscreen.matches("f", mac_cmd_ctrl, true));
    assert!(!fullscreen.matches("f", mac_cmd, true), "缺少 ⌃ 不得触发全屏");
    assert!(!fullscreen.matches(
        "f",
        KeyMods {
            control: true,
            platform: true,
            alt: true,
            ..Default::default()
        },
        true
    ));

    let ctrl_k = Chord::parse("ctrl+k").unwrap();
    assert!(ctrl_k.matches("k", mac_ctrl, true));
    assert!(!ctrl_k.matches("k", mac_cmd_ctrl, true), "⌘ 不得混入 ⌃K");

    let capture = Chord::parse("mod+alt+v").unwrap();
    assert!(capture.matches("v", mac_cmd_alt, true));
    assert!(!capture.matches(
        "v",
        KeyMods {
            platform: true,
            control: true,
            alt: true,
            ..Default::default()
        },
        true
    ));

    // Windows / Linux：Ctrl 仍等同 mod，多余 Alt/Shift 与裸修饰键照旧拒绝。
    let win_ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    assert!(find.matches("f", win_ctrl, false));
    assert!(!find.matches(
        "f",
        KeyMods {
            control: true,
            alt: true,
            ..Default::default()
        },
        false
    ));
    assert!(!find.matches(
        "f",
        KeyMods {
            control: true,
            shift: true,
            ..Default::default()
        },
        false
    ));
    assert!(!find.matches("f", KeyMods::default(), false));
    let win_f11 = Chord::parse("f11").unwrap();
    assert!(win_f11.matches("f11", KeyMods::default(), false));
    assert!(!win_f11.matches("f11", win_ctrl, false));
    let win_shift_f6 = Chord::parse("shift+f6").unwrap();
    assert!(win_shift_f6.matches(
        "f6",
        KeyMods {
            shift: true,
            ..Default::default()
        },
        false
    ));
    assert!(!win_shift_f6.matches(
        "f6",
        KeyMods {
            control: true,
            shift: true,
            ..Default::default()
        },
        false
    ));
}

#[::core::prelude::v1::test]
fn recording_rejects_system_keys_and_modifier_only() {
    let mac_ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    assert_eq!(Chord::from_event("control", mac_ctrl, true), None);
    assert_eq!(Chord::from_event("shift", KeyMods { shift: true, ..Default::default() }, false), None);
    assert!(Chord::from_event("k", KeyMods::default(), false).unwrap().is_recordable());
    assert!(Chord::from_event("k", mac_ctrl, true).unwrap().is_recordable());
    assert!(!Chord::from_event("escape", KeyMods::default(), false).unwrap().is_recordable());
    assert!(!Chord::from_event("space", KeyMods::default(), false).unwrap().is_recordable());
    assert!(!Chord::from_event("enter", KeyMods::default(), false).unwrap().is_recordable());
    assert!(!Chord::from_event("up", KeyMods::default(), false).unwrap().is_recordable());
    assert!(Chord::from_event("backspace", KeyMods::default(), false).unwrap().is_recordable());
    assert!(Chord::from_event("enter", KeyMods { control: true, ..Default::default() }, false).unwrap().is_recordable());

    let recorded = Chord::from_event("k", mac_ctrl, true).unwrap();
    assert_eq!(recorded, Chord::parse("ctrl+k").unwrap());
    let recorded_win = Chord::from_event("K", KeyMods { control: true, shift: true, ..Default::default() }, false).unwrap();
    assert_eq!(recorded_win, Chord::parse("mod+shift+k").unwrap());
}

#[::core::prelude::v1::test]
fn custom_overrides_change_matching_conflicts_and_reset() {
    let mut overrides = BTreeMap::new();
    assert_eq!(
        matched_command("k", KeyMods { control: true, ..Default::default() }, false, &overrides)
            .map(|s| s.id),
        Some("search.panel")
    );

    // 自定义搜索为 mod+p：新键生效，旧键失效。
    overrides.insert("search.panel".into(), "mod+p".into());
    assert_eq!(
        matched_command("p", KeyMods { control: true, ..Default::default() }, false, &overrides)
            .map(|s| s.id),
        Some("search.panel")
    );
    assert_eq!(
        matched_command("k", KeyMods { control: true, ..Default::default() }, false, &overrides)
            .map(|s| s.id),
        None
    );

    // 冲突检测：mod+v 已被粘贴占用。
    let paste = Chord::parse("mod+v").unwrap();
    let conflict = find_conflict("search.panel", &paste, &overrides).expect("应检测到冲突");
    assert_eq!(conflict.id, "item.paste");

    // 覆盖为非法和弦时回退默认。
    overrides.insert("search.panel".into(), "not a chord".into());
    assert_eq!(
        effective_chord_with("search.panel", &overrides).unwrap(),
        Chord::parse("mod+k").unwrap()
    );

    // 全局缓存同步后，无 AppView 的提示入口也跟随自定义。
    overrides.insert("search.panel".into(), "mod+p".into());
    sync_global_overrides(&overrides);
    assert_eq!(
        Chord::parse("mod+p").unwrap().label(crate::platform::caps()),
        crate::keymap::command_combo_label("search.panel")
    );
    sync_global_overrides(&BTreeMap::new());
}

#[::core::prelude::v1::test]
fn filtered_rows_support_query_and_custom_bindings() {
    let mut overrides = BTreeMap::new();
    let all = filtered_rows("", &overrides, win());
    assert_eq!(all.len(), ShortcutGroupId::ALL.len());
    let total: usize = all.iter().map(|(_, rows)| rows.len()).sum();
    // Windows 的最小化交给系统窗口菜单。
    assert_eq!(total, COMMANDS.len() - 1);

    let by_key = filtered_rows("ctrl", &overrides, win());
    assert!(!by_key.is_empty());
    assert!(by_key.iter().flat_map(|(_, r)| r).any(|r| r.spec.id == "search.panel"));

    let by_label = filtered_rows("归档", &overrides, win());
    assert!(
        by_label
            .iter()
            .flat_map(|(_, r)| r)
            .any(|r| r.spec.id == "item.archive")
    );

    overrides.insert("search.panel".into(), "mod+p".into());
    let custom = filtered_rows("mod+p", &overrides, win());
    assert!(
        custom
            .iter()
            .flat_map(|(_, r)| r)
            .any(|r| r.spec.id == "search.panel" && r.custom)
    );
    assert!(filtered_rows("语音转文字", &overrides, win()).is_empty());
}

#[::core::prelude::v1::test]
fn wire_round_trip_preserves_plus_and_backslash() {
    for wire in ["mod+=", "mod+-", "mod+\\", "shift+?", "mod+alt+v", "backspace", "up", "mod+shift+a"] {
        let chord = Chord::parse(wire).unwrap();
        let encoded = chord.to_wire();
        assert_eq!(Chord::parse(&encoded).unwrap(), chord, "wire={wire} encoded={encoded}");
    }
    // 单字符 "+" 视为等号键，且可无损往返。
    let plus = Chord::parse("+").expect("单字符 + 应解析为等号键");
    assert_eq!(plus.key, "=");
    assert!(!plus.mod_key && !plus.ctrl && !plus.alt && !plus.shift);
    assert_eq!(plus.key, Chord::parse("mod+=").unwrap().key);
    assert_eq!(Chord::parse(&plus.to_wire()).unwrap(), plus);
}

#[::core::prelude::v1::test]
fn system_rows_appear_once_and_keep_legacy_paste_with_unassigned_new_actions() {
    let overrides = BTreeMap::new();
    for platform in [win(), mac(), linux()] {
        let groups = filtered_rows("", &overrides, platform);
        let rows: Vec<_> = groups.iter().flat_map(|(_, rows)| rows)
            .filter(|row| row.spec.is_system()).collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].spec.id, "global.capture");
        assert_eq!(rows[0].chord.as_ref().unwrap().to_wire(), "mod+alt+v");
        assert!(rows[1..].iter().all(|row| row.chord.is_none()));
    }
    let matching = filtered_rows("全局快捷粘贴", &overrides, win());
    assert_eq!(matching[0].1.len(), 1);
    assert_eq!(matching[0].1[0].spec.id, "global.capture");
}

#[::core::prelude::v1::test]
fn legacy_shortcut_overrides_and_platform_window_defaults() {
    let mut overrides = BTreeMap::from([
        ("search.panel".into(), "mod+p".into()),
        ("global.capture".into(), "mod+alt+g".into()),
    ]);
    assert_eq!(effective_chord_with("search.panel", &overrides).unwrap().to_wire(), "mod+p");
    assert_eq!(effective_chord_with("global.capture", &overrides).unwrap().to_wire(), "mod+alt+g");
    assert_eq!(effective_chord_with("global.search", &overrides), None);
    assert_eq!(effective_chord_with("global.visibility", &overrides), None);
    let ctrl_alt = KeyMods { control: true, alt: true, ..Default::default() };
    assert!(matched_command("g", ctrl_alt, false, &overrides).is_none());
    assert_eq!(matched_command("f11", KeyMods::default(), false, &overrides).unwrap().id, "window.fullscreen");
    assert!(matched_command("f11", KeyMods::default(), true, &overrides).is_none());
    assert_eq!(matched_command("m", KeyMods { platform: true, ..Default::default() }, true, &overrides).unwrap().id, "window.minimize");
    write_override(&mut overrides, "global.search", &Chord::parse("mod+alt+k").unwrap());
    assert!(reset_override(&mut overrides, "global.search"));
    assert_eq!(effective_chord_with("global.search", &overrides), None);
}

#[::core::prelude::v1::test]
fn legacy_shift_f6_keeps_its_owner_and_restores_focus_cycle_after_reset() {
    let key = "f6";
    let mods = KeyMods { shift: true, ..Default::default() };
    let mut overrides = BTreeMap::from([("search.panel".into(), "shift+f6".into())]);

    for platform in [mac(), win(), linux()] {
        let window_action = |overrides: &BTreeMap<_, _>| {
            crate::keymap::window_command(key, mods, platform, overrides)
        };
        let focus_chord = |overrides: &BTreeMap<_, _>| {
            filtered_rows("聚焦上一区域", overrides, platform)
                .into_iter().flat_map(|(_, rows)| rows)
                .find(|row| row.spec.id == "focus.previous").unwrap().chord
        };
        assert_eq!(window_action(&overrides), None);
        assert_eq!(focus_chord(&overrides), None);
        assert_eq!(matched_command(key, mods, platform.is_macos, &overrides).unwrap().id, "search.panel");
        let mut reset = overrides.clone();
        assert!(reset_override(&mut reset, "search.panel"));
        assert_eq!(window_action(&reset), Some("focus.previous"));
        assert_eq!(focus_chord(&reset).unwrap().to_wire(), "shift+f6");
    }

    let chord = Chord::parse("shift+f6").unwrap();
    assert!(find_conflict("search.panel", &chord, &overrides).is_none());
    assert!(reset_all_overrides(&mut overrides));
}

#[::core::prelude::v1::test]
fn mac_global_capture_default_chord_and_recording_validation() {
    let global = find_command("global.capture").unwrap();
    // 默认 mod+alt+v 在 macOS 显示为 ⌥⌘V，不与系统 ⌘V / ⌥⇧⌘V 冲突。
    let chord = Chord::parse(global.default_chord).unwrap();
    assert_eq!(chord.label(mac()), "⌥⌘V");
    assert!(find_conflict("global.capture", &chord, &BTreeMap::new()).is_none());
    assert_ne!(Chord::parse("mod+v").unwrap(), chord);
    assert_ne!(Chord::parse("alt+shift+mod+v").unwrap(), chord);

    // 录制校验：macOS 下区分 ⌘ 与 ⌃，无修饰键或无法映射为 ANSI 键码的组合拒收。
    assert!(validate_recorded_chord("global.capture", &chord).is_ok());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("ctrl+alt+v").unwrap()).is_ok());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("mod+shift+k").unwrap()).is_ok());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("k").unwrap()).is_err());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("space").unwrap()).is_err());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("mod+f13").unwrap()).is_err());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("shift+?").unwrap()).is_err());
}

#[::core::prelude::v1::test]
fn global_capture_recording_rejects_plain_keys_and_unregistrable_combos() {
    assert!(validate_recorded_chord("global.capture", &Chord::parse("k").unwrap()).is_err());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("space").unwrap()).is_err());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("enter").unwrap()).is_err());
    assert!(
        validate_recorded_chord("global.capture", &Chord::parse("mod+f13").unwrap()).is_err(),
        "无法被系统热键层解析的键必须拒收"
    );
    assert!(validate_recorded_chord("global.capture", &Chord::parse("mod+alt+v").unwrap()).is_ok());
    assert!(validate_recorded_chord("global.capture", &Chord::parse("ctrl+shift+k").unwrap()).is_ok());
    // 普通命令不受全局热键修饰键规则影响。
    assert!(validate_recorded_chord("search.panel", &Chord::parse("k").unwrap()).is_ok());
}

#[::core::prelude::v1::test]
fn reader_overlay_copy_follows_item_copy_override() {
    let ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    let ctrl_shift = KeyMods {
        control: true,
        shift: true,
        ..Default::default()
    };
    let overrides = BTreeMap::new();
    assert_eq!(
        reader_overlay_action("c", ctrl, false, &overrides),
        Some(ReaderOverlayAction::Copy)
    );
    assert_eq!(
        reader_overlay_action("escape", KeyMods::default(), false, &overrides),
        Some(ReaderOverlayAction::Close)
    );

    let mut custom = BTreeMap::new();
    custom.insert("item.copy".into(), "mod+shift+c".into());
    assert_eq!(
        reader_overlay_action("c", ctrl, false, &custom),
        None,
        "旧键位在改键后不应再触发阅读叠层复制"
    );
    assert_eq!(
        reader_overlay_action("c", ctrl_shift, false, &custom),
        Some(ReaderOverlayAction::Copy),
        "新键位应对阅读叠层同步生效"
    );
}

#[::core::prelude::v1::test]
fn conflict_swap_and_reset_restore_defaults_cleanly() {
    let mut overrides = BTreeMap::new();
    // 全局搜索改到 mod+p 不冲突；再把它改到 settings.open 的 mod+, 进入冲突。
    overrides.insert("search.panel".into(), "mod+p".into());
    let proposed = Chord::parse("mod+,").unwrap();
    let conflict = find_conflict("search.panel", &proposed, &overrides).expect("应与打开设置冲突");
    assert_eq!(conflict.id, "settings.open");
    let pending = PendingConflict {
        command_id: "search.panel",
        chord: proposed,
        conflict_id: conflict.id,
    };
    apply_conflict_swap(&mut overrides, &pending);
    // 交换后两者各有唯一键位：搜索=mod+,，打开设置=搜索旧键 mod+p。
    assert_eq!(
        effective_chord_with("search.panel", &overrides).unwrap(),
        Chord::parse("mod+,").unwrap()
    );
    assert_eq!(
        effective_chord_with("settings.open", &overrides).unwrap(),
        Chord::parse("mod+p").unwrap()
    );
    assert!(find_conflict("search.panel", &Chord::parse("mod+,").unwrap(), &overrides).is_none());

    // 单项恢复默认：删除覆盖并回到默认 mod+k。
    assert!(reset_override(&mut overrides, "search.panel"));
    assert_eq!(
        effective_chord_with("search.panel", &overrides).unwrap(),
        Chord::parse("mod+k").unwrap()
    );
    assert!(!reset_override(&mut overrides, "search.panel"));

    // 全部恢复默认：覆盖表清空，后续再次重置为无操作。
    assert!(reset_all_overrides(&mut overrides));
    assert!(overrides.is_empty());
    assert!(!reset_all_overrides(&mut overrides));
}

#[::core::prelude::v1::test]
fn global_hotkey_defaults_are_consistent_across_platforms() {
    let capture = find_command("global.capture").unwrap();
    let chord = Chord::parse(capture.default_chord).unwrap();
    assert_eq!(chord.label(mac()), "⌥⌘V");
    assert_eq!(chord.label(win()), "Ctrl+Alt+V");
    assert_eq!(chord.label(linux()), "Ctrl+Alt+V");
    // 其余全局热键默认不预占组合键：全新安装关闭时不会注册任何全局热键。
    for id in ["global.visibility", "global.search"] {
        let spec = find_command(id).unwrap();
        assert!(spec.default_chord.is_empty(), "{id} 默认留空");
        assert!(Chord::parse(spec.default_chord).is_none());
    }
}
