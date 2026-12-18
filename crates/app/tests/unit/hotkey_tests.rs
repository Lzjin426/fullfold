use super::{
    MAC_MOD_CMD, MAC_MOD_CONTROL, MAC_MOD_OPTION, MAC_MOD_SHIFT, MOD_ALT, MOD_CONTROL,
    MOD_SHIFT, hotkey_spec, mac_hotkey_spec, mac_key_code, mac_modifiers, platform_hotkey_spec,
    vk_for_key,
};
use crate::keymap::Chord;

#[test]
fn parses_modifier_combo_to_windows_hotkey_spec() {
    let chord = Chord::parse("mod+alt+v").unwrap();
    assert_eq!(hotkey_spec(&chord), Some((MOD_CONTROL | MOD_ALT, 0x56)));
    let ctrl_shift = Chord::parse("ctrl+shift+k").unwrap();
    assert_eq!(
        hotkey_spec(&ctrl_shift),
        Some((MOD_CONTROL | MOD_SHIFT, 0x4B))
    );
    assert_eq!(hotkey_spec(&Chord::parse("k").unwrap()), None);
    assert_eq!(vk_for_key("1"), Some(0x31));
    assert_eq!(vk_for_key("pagedown"), Some(0x22));
    assert_eq!(vk_for_key("f13"), None);
}

#[test]
fn mac_carbon_spec_distinguishes_cmd_ctrl_alt_and_shift() {
    let paste = Chord::parse("mod+alt+v").unwrap();
    assert_eq!(
        mac_hotkey_spec(&paste),
        Some((MAC_MOD_CMD | MAC_MOD_OPTION, 0x09)),
        "⌥⌘V：cmdKey|optionKey + kVK_ANSI_V"
    );
    let cmd_k = Chord::parse("mod+k").unwrap();
    let ctrl_k = Chord::parse("ctrl+k").unwrap();
    assert_eq!(mac_hotkey_spec(&cmd_k), Some((MAC_MOD_CMD, 0x28)));
    assert_eq!(mac_hotkey_spec(&ctrl_k), Some((MAC_MOD_CONTROL, 0x28)));
    assert_ne!(
        mac_modifiers(&cmd_k),
        mac_modifiers(&ctrl_k),
        "⌘ 与 ⌃ 不得混为一位"
    );
    let all = Chord::parse("mod+ctrl+alt+shift+1").unwrap();
    assert_eq!(
        mac_hotkey_spec(&all),
        Some((
            MAC_MOD_CMD | MAC_MOD_CONTROL | MAC_MOD_OPTION | MAC_MOD_SHIFT,
            0x12
        ))
    );
    // 无修饰键与非法键一律拒绝。
    assert_eq!(mac_hotkey_spec(&Chord::parse("k").unwrap()), None);
    assert_eq!(mac_hotkey_spec(&Chord::parse("space").unwrap()), None);
    assert_eq!(mac_hotkey_spec(&Chord::parse("mod+f13").unwrap()), None);
    assert_eq!(mac_hotkey_spec(&Chord::parse("shift+?").unwrap()), None);
}

#[test]
fn mac_ansi_key_codes_cover_letters_digits_punctuation_and_navigation() {
    let expected = [
        ("a", 0x00),
        ("s", 0x01),
        ("d", 0x02),
        ("f", 0x03),
        ("h", 0x04),
        ("g", 0x05),
        ("z", 0x06),
        ("x", 0x07),
        ("c", 0x08),
        ("v", 0x09),
        ("b", 0x0B),
        ("q", 0x0C),
        ("w", 0x0D),
        ("e", 0x0E),
        ("r", 0x0F),
        ("y", 0x10),
        ("t", 0x11),
        ("o", 0x1F),
        ("u", 0x20),
        ("i", 0x22),
        ("p", 0x23),
        ("l", 0x25),
        ("j", 0x26),
        ("k", 0x28),
        ("n", 0x2D),
        ("m", 0x2E),
        ("1", 0x12),
        ("2", 0x13),
        ("3", 0x14),
        ("4", 0x15),
        ("5", 0x17),
        ("6", 0x16),
        ("7", 0x1A),
        ("8", 0x1C),
        ("9", 0x19),
        ("0", 0x1D),
        (",", 0x2B),
        ("-", 0x1B),
        (".", 0x2F),
        ("/", 0x2C),
        (";", 0x29),
        ("'", 0x27),
        ("[", 0x21),
        ("\\", 0x2A),
        ("]", 0x1E),
        ("=", 0x18),
        ("`", 0x32),
        ("space", 0x31),
        ("enter", 0x24),
        ("tab", 0x30),
        ("backspace", 0x33),
        ("escape", 0x35),
        ("home", 0x73),
        ("end", 0x77),
        ("pageup", 0x74),
        ("pagedown", 0x79),
        ("left", 0x7B),
        ("right", 0x7C),
        ("down", 0x7D),
        ("up", 0x7E),
    ];
    assert_eq!(expected.len(), 60, "应覆盖 ANSI 60 个常用键位");
    for (key, code) in expected {
        assert_eq!(mac_key_code(key), Some(code), "ANSI 键码不匹配：{key}");
    }
    assert_eq!(mac_key_code("K"), Some(0x28), "大写字母应归一");
    assert_eq!(mac_key_code("f13"), None);
}

#[test]
fn platform_hotkey_spec_follows_current_target() {
    let chord = Chord::parse("mod+alt+v").unwrap();
    let resolved = platform_hotkey_spec(&chord).expect("默认和弦必须可解析");
    #[cfg(target_os = "macos")]
    assert_eq!(resolved, mac_hotkey_spec(&chord).unwrap());
    #[cfg(target_os = "linux")]
    assert_eq!(resolved, super::x11::spec(&chord).unwrap());
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    assert_eq!(resolved, hotkey_spec(&chord).unwrap());
}

#[test]
fn xwayland_is_never_used_for_wayland_global_shortcuts() {
    use super::{LinuxBackend::*, linux_backend};
    assert_eq!(linux_backend(Some("wayland"), false, true), Wayland);
    assert_eq!(linux_backend(None, true, true), Wayland);
    assert_eq!(linux_backend(Some("x11"), false, true), X11);
    assert_eq!(linux_backend(None, false, false), Unavailable);
}

#[test]
fn registration_transaction_releases_new_keys_and_keeps_old_keys_on_failure() {
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Fake((u32, u32), Rc<RefCell<Vec<(u32, u32)>>>);
    impl Drop for Fake {
        fn drop(&mut self) {
            self.1.borrow_mut().push(self.0);
        }
    }

    let old = (1, 1);
    let new = (1, 2);
    let conflict = (1, 3);
    let dropped = Rc::new(RefCell::new(Vec::new()));
    let register = |_, key| {
        if key == conflict {
            Err("occupied")
        } else {
            Ok(Fake(key, dropped.clone()))
        }
    };
    let mut live = super::Registrations {
        entries: Default::default(),
        next_token: 0,
    };
    live.stage([old], register).unwrap();
    let old_token = live.entries[&old].0;
    assert_eq!(live.stage([old, new, conflict], register), Err("occupied"));
    assert_eq!(live.entries.len(), 1);
    assert_eq!(live.entries[&old].0, old_token);
    assert_eq!(&*dropped.borrow(), &[new]);
    live.stage([old, new], register).unwrap();
    assert_ne!(live.entries[&new].0, old_token);
    drop(live);
    assert_eq!(&*dropped.borrow(), &[new, old, new]);
}

#[test]
fn legacy_settings_only_request_capture_and_switch_off_releases_desired_binding() {
    let overrides = std::collections::BTreeMap::new();
    let active = super::Runtime::desired(&overrides, true);
    assert_eq!(active.len(), 1);
    assert!(active[super::CAPTURE].is_ok());
    assert!(super::Runtime::desired(&overrides, false).is_empty());
}
