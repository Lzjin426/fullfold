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

#[test]
fn capture_retry_recovers_after_occupant_releases_and_rebind_or_disable_releases_old_key() {
    use super::{CAPTURE, FAILED, Runtime, test_backend};

    test_backend::clear();
    let (tx, _rx) = async_channel::unbounded();
    let chord_a = Chord::parse("mod+alt+shift+k").unwrap();
    let chord_b = Chord::parse("mod+alt+shift+j").unwrap();
    let native_a = super::validated_platform_spec(&chord_a).unwrap();
    let native_b = super::validated_platform_spec(&chord_b).unwrap();
    let overrides = BTreeMap::from([(CAPTURE.to_string(), chord_a.to_wire())]);

    // 首次启动即被其它应用占用：保留原设置并记录对应行错误。
    test_backend::occupy(native_a);
    let mut runtime = Runtime::new(tx.clone(), &overrides, true);
    runtime.set_capture_window_open(true);
    assert_eq!(runtime.registration_error(CAPTURE), Some(FAILED));
    assert!(runtime.can_retry(CAPTURE));
    // 占用未释放前重试仍然失败，不伪造成功。
    assert_eq!(runtime.retry(CAPTURE), Err(FAILED));
    assert_eq!(runtime.registration_error(CAPTURE), Some(FAILED));
    // 释放后原位重试成功，无需重启。
    test_backend::release(native_a);
    assert_eq!(runtime.retry(CAPTURE), Ok(()));
    assert_eq!(runtime.registration_error(CAPTURE), None);
    assert!(!runtime.can_retry(CAPTURE));
    assert!(test_backend::is_registered(native_a));

    // 改键到仍被占用的新键：保留旧注册与旧键位，失败不落盘（取消改键的运行时底座）。
    test_backend::occupy(native_b);
    let rebound = BTreeMap::from([(CAPTURE.to_string(), chord_b.to_wire())]);
    assert_eq!(runtime.reconfigure(&rebound, true), Err(FAILED));
    assert!(test_backend::is_registered(native_a), "失败改键不得丢掉原热键");
    assert!(!test_backend::is_registered(native_b));
    assert_eq!(runtime.registration_error(CAPTURE), None);
    // 释放后改键成功：新键生效、旧键释放。
    test_backend::release(native_b);
    runtime.reconfigure(&rebound, true).unwrap();
    assert!(!test_backend::is_registered(native_a), "改键后旧键必须释放");
    assert!(test_backend::is_registered(native_b), "改键后新键应生效");

    // 关闭开关释放当前热键；重启读取关闭值后不注册。
    runtime.set_capture_enabled(&rebound, false);
    assert!(!test_backend::is_registered(native_b), "关闭后必须释放");
    assert_eq!(runtime.registration_error(CAPTURE), None);
    drop(runtime);
    let mut restarted = Runtime::new(tx.clone(), &rebound, false);
    restarted.set_capture_window_open(true);
    assert!(!test_backend::is_registered(native_b), "重启关闭不注册");
    assert_eq!(restarted.registration_error(CAPTURE), None);

    // 关闭态重新开启时被占用：保留期望绑定并显示错误，释放后重试成功。
    test_backend::occupy(native_b);
    restarted.set_capture_enabled(&rebound, true);
    assert_eq!(restarted.registration_error(CAPTURE), Some(FAILED));
    assert!(restarted.can_retry(CAPTURE));
    test_backend::release(native_b);
    assert_eq!(restarted.retry(CAPTURE), Ok(()));
    assert!(test_backend::is_registered(native_b));
    drop(restarted);
    assert!(!test_backend::is_registered(native_b), "退出时释放全部注册");
    test_backend::clear();
}

#[test]
fn other_global_hotkeys_report_independent_errors_and_retry_in_place() {
    use super::{FAILED, Runtime, SEARCH, VISIBILITY, test_backend};

    test_backend::clear();
    let (tx, _rx) = async_channel::unbounded();
    let visibility = Chord::parse("mod+alt+shift+l").unwrap();
    let search = Chord::parse("mod+alt+shift+m").unwrap();
    let visibility_native = super::validated_platform_spec(&visibility).unwrap();
    let search_native = super::validated_platform_spec(&search).unwrap();
    let overrides = BTreeMap::from([
        (VISIBILITY.to_string(), visibility.to_wire()),
        (SEARCH.to_string(), search.to_wire()),
    ]);

    test_backend::occupy(visibility_native);
    let mut runtime = Runtime::new(tx, &overrides, false);
    assert_eq!(runtime.registration_error(VISIBILITY), Some(FAILED));
    assert!(runtime.can_retry(VISIBILITY));
    assert_eq!(runtime.registration_error(SEARCH), None, "其它热键不受牵连");
    assert!(test_backend::is_registered(search_native));
    test_backend::release(visibility_native);
    assert_eq!(runtime.retry(VISIBILITY), Ok(()));
    assert!(test_backend::is_registered(visibility_native));
    assert_eq!(runtime.registration_error(SEARCH), None);
    drop(runtime);
    test_backend::clear();
}
