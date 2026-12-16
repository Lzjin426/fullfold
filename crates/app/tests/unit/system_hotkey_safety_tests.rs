use std::collections::BTreeMap;

use crate::keymap::Chord;

fn shift_typing_wires() -> [&'static str; 6] {
    [
        "shift+a",
        "shift+1",
        "shift+space",
        "shift+plus",
        "shift+?",
        "shift+é",
    ]
}

#[test]
fn typing_keys_are_unsafe_shift_chords() {
    for wire in shift_typing_wires() {
        let chord = Chord::parse(wire).unwrap();
        assert!(super::unsafe_shift_chord(&chord), "{wire}");
        assert!(super::hotkey_spec(&chord).is_none(), "{wire}");
        #[cfg(target_os = "linux")]
        assert!(super::x11::spec(&chord).is_none(), "{wire}");
    }
    for wire in [
        "ctrl+shift+a",
        "alt+shift+space",
        "mod+shift+a",
        "mod+alt+shift+1",
        "shift+left",
    ] {
        let chord = Chord::parse(wire).unwrap();
        assert!(!super::unsafe_shift_chord(&chord), "{wire}");
        assert!(super::hotkey_spec(&chord).is_some(), "{wire}");
        #[cfg(target_os = "linux")]
        assert!(super::x11::spec(&chord).is_some(), "{wire}");
    }
}

#[test]
fn shift_typing_global_hotkeys_rejected_for_all_system_actions() {
    let commands = [super::CAPTURE, super::VISIBILITY, super::SEARCH];
    for wire in shift_typing_wires() {
        let chord = Chord::parse(wire).unwrap();
        for command in commands {
            assert_eq!(
                crate::keymap::validate_recorded_chord(command, &chord),
                Err(super::UNSAFE_SHIFT),
                "{command} recording {wire}"
            );
            let overrides = BTreeMap::from([(command.to_string(), wire.to_string())]);
            assert_eq!(
                super::Runtime::desired(&overrides, true).get(command),
                Some(&Err(super::UNSAFE_SHIFT)),
                "{command} old config {wire}"
            );
        }
    }
    let valid_wires = [
        (super::CAPTURE, "mod+alt+v"),
        (super::VISIBILITY, "mod+alt+h"),
        (super::SEARCH, "mod+alt+k"),
    ];
    let valid = valid_wires
        .iter()
        .map(|(command, wire)| ((*command).to_string(), (*wire).to_string()))
        .collect::<BTreeMap<_, _>>();
    let desired = super::Runtime::desired(&valid, true);
    for (command, wire) in valid_wires {
        assert!(
            desired.get(command).is_some_and(|result| result.is_ok()),
            "{command} desired {wire}"
        );
        assert!(
            crate::keymap::validate_recorded_chord(command, &Chord::parse(wire).unwrap()).is_ok(),
            "{command} validate {wire}"
        );
    }
    for wire in ["mod+shift+a", "ctrl+shift+1", "alt+shift+space", "shift+left"] {
        let chord = Chord::parse(wire).unwrap();
        for command in commands {
            assert!(
                crate::keymap::validate_recorded_chord(command, &chord).is_ok(),
                "{command} valid {wire}"
            );
        }
    }
}

#[test]
fn old_shift_typing_config_never_reaches_native_registration() {
    let overrides = BTreeMap::from([
        (super::CAPTURE.to_string(), "shift+a".to_string()),
        (super::VISIBILITY.to_string(), "shift+1".to_string()),
        (super::SEARCH.to_string(), "shift+space".to_string()),
    ]);
    let desired = super::Runtime::desired(&overrides, true);
    for command in [super::CAPTURE, super::VISIBILITY, super::SEARCH] {
        assert_eq!(
            desired.get(command),
            Some(&Err(super::UNSAFE_SHIFT)),
            "{command} must be rejected before native registration"
        );
    }
    if std::env::var("FULLFOLD_NO_HOTKEY").as_deref() == Ok("1") {
        return;
    }
    let (tx, _rx) = async_channel::unbounded();
    let mut runtime = super::Runtime::new(tx, &overrides, true);
    assert_eq!(
        runtime.registration_error(super::VISIBILITY),
        Some(super::UNSAFE_SHIFT)
    );
    assert_eq!(
        runtime.registration_error(super::SEARCH),
        Some(super::UNSAFE_SHIFT)
    );
    runtime.set_capture_window_open(true);
    assert_eq!(
        runtime.registration_error(super::CAPTURE),
        Some(super::UNSAFE_SHIFT)
    );
}
