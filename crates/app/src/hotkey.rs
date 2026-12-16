//! System hotkeys. A settings change stages the new registrations before releasing the old ones.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::collections::BTreeMap;

use crate::keymap::Chord;

#[cfg(target_os = "macos")]
#[path = "hotkey_macos.rs"]
mod macos;

#[cfg(target_os = "windows")]
#[path = "platform/hotkey_windows.rs"]
mod windows;
#[cfg(target_os = "linux")]
#[path = "platform/hotkey_x11.rs"]
mod x11;

pub(crate) type Token = u64;
#[derive(Clone, Copy)]
pub(crate) struct Press {
    pub(crate) token: Token,
    pub(crate) x11_time: Option<u32>,
}

impl Press {
    fn new(token: Token) -> Self {
        Self {
            token,
            x11_time: None,
        }
    }
}

type NativeChord = (u32, u32);
type Command = &'static str;
type Sender = async_channel::Sender<Press>;
type Desired = BTreeMap<Command, Result<NativeChord, &'static str>>;

pub(crate) const CAPTURE: &str = "global.capture";
pub(crate) const VISIBILITY: &str = "global.visibility";
pub(crate) const SEARCH: &str = "global.search";
const FAILED: &str = "系统未能注册该全局热键，原设置已保留";
pub(crate) const UNAVAILABLE: &str = "当前桌面不支持 Fullfold 全局热键，仍可使用应用内快捷键";
pub(crate) const WAYLAND: &str = "Fullfold 在 Wayland 下暂未提供跨应用快捷键，请使用应用内快捷键";

pub(crate) fn unavailable_reason() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    {
        return match linux_backend(
            std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
            std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var_os("WAYLAND_SOCKET").is_some(),
            std::env::var_os("DISPLAY").is_some(),
        ) {
            LinuxBackend::X11 => None,
            LinuxBackend::Wayland => Some(WAYLAND),
            LinuxBackend::Unavailable => Some(UNAVAILABLE),
        };
    }
    #[cfg(not(target_os = "linux"))]
    {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            None
        } else {
            Some(UNAVAILABLE)
        }
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinuxBackend {
    X11,
    Wayland,
    Unavailable,
}

#[cfg(any(target_os = "linux", test))]
fn linux_backend(session: Option<&str>, wayland: bool, x11: bool) -> LinuxBackend {
    if session == Some("wayland") || wayland {
        LinuxBackend::Wayland
    } else if x11 {
        LinuxBackend::X11
    } else {
        LinuxBackend::Unavailable
    }
}

/// 平台修饰键位（Windows RegisterHotKey 常量；其他平台复用解析逻辑便于单测）。
pub(crate) const MOD_ALT: u32 = 0x0001;
pub(crate) const MOD_CONTROL: u32 = 0x0002;
pub(crate) const MOD_SHIFT: u32 = 0x0004;

/// macOS Carbon 修饰键位（`Events.h`）：与 Windows 不同，`⌘` 和 `⌃` 必须分开。
#[allow(dead_code)]
pub(crate) const MAC_MOD_CMD: u32 = 0x0100;
#[allow(dead_code)]
pub(crate) const MAC_MOD_SHIFT: u32 = 0x0200;
#[allow(dead_code)]
pub(crate) const MAC_MOD_OPTION: u32 = 0x0800;
#[allow(dead_code)]
pub(crate) const MAC_MOD_CONTROL: u32 = 0x1000;

const UNSAFE_SHIFT: &str = "输入字符的全局热键还需包含 Ctrl 或 Alt，避免拦截正常输入";
const UNSUPPORTED_CHORD: &str = "该组合键无法注册为全局热键，请换一组按键";

fn shift_is_typing(shift_only: bool, printable: bool) -> bool {
    shift_only && printable
}

fn printable_key(key: &str) -> bool {
    key == "space" || (key.chars().count() == 1 && !key.chars().any(char::is_control))
}

/// 仅 Shift + 可打印键会吞掉正常打字：全局热键必须再带平台主修饰键
/// （macOS ⌘/⌥/⌃，Windows/Linux Ctrl/Alt）。
fn unsafe_shift_chord(chord: &Chord) -> bool {
    shift_is_typing(
        chord.shift && !chord.mod_key && !chord.ctrl && !chord.alt,
        printable_key(&chord.key),
    )
}

pub(crate) fn validated_platform_spec(chord: &Chord) -> Result<NativeChord, &'static str> {
    if unsafe_shift_chord(chord) {
        return Err(UNSAFE_SHIFT);
    }
    platform_hotkey_spec(chord).ok_or(UNSUPPORTED_CHORD)
}

/// 把 keymap 和弦解析为 Windows（修饰键位, 虚拟键码）；不支持返回 None。
pub(crate) fn hotkey_spec(chord: &Chord) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    if chord.mod_key || chord.ctrl {
        mods |= MOD_CONTROL;
    }
    if chord.alt {
        mods |= MOD_ALT;
    }
    if chord.shift {
        mods |= MOD_SHIFT;
    }
    if mods == 0 || unsafe_shift_chord(chord) {
        return None;
    }
    let vk = vk_for_key(&chord.key)?;
    Some((mods, vk))
}

/// macOS Carbon 修饰键位：`mod`→cmdKey、`ctrl`→controlKey、`alt`→optionKey、`shift`→shiftKey。
#[allow(dead_code)]
pub(crate) fn mac_modifiers(chord: &Chord) -> u32 {
    let mut mods = 0u32;
    if chord.mod_key {
        mods |= MAC_MOD_CMD;
    }
    if chord.ctrl {
        mods |= MAC_MOD_CONTROL;
    }
    if chord.alt {
        mods |= MAC_MOD_OPTION;
    }
    if chord.shift {
        mods |= MAC_MOD_SHIFT;
    }
    mods
}

/// 把 keymap 和弦解析为 macOS Carbon（修饰键位, ANSI 虚拟键码）；不支持返回 None。
#[allow(dead_code)]
pub(crate) fn mac_hotkey_spec(chord: &Chord) -> Option<(u32, u32)> {
    let mods = mac_modifiers(chord);
    if mods == 0 {
        return None;
    }
    let key = mac_key_code(&chord.key)?;
    Some((mods, key))
}

/// 当前平台系统热键层是否可解析该和弦（录制校验与平台能力一致）。
pub(crate) fn platform_hotkey_spec(chord: &Chord) -> Option<(u32, u32)> {
    #[cfg(target_os = "macos")]
    return mac_hotkey_spec(chord);
    #[cfg(target_os = "linux")]
    return x11::spec(chord);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    hotkey_spec(chord)
}

fn vk_for_key(key: &str) -> Option<u32> {
    match key {
        "enter" => Some(0x0D),
        "tab" => Some(0x09),
        "backspace" => Some(0x08),
        "escape" => Some(0x1B),
        "space" => Some(0x20),
        "left" => Some(0x25),
        "up" => Some(0x26),
        "right" => Some(0x27),
        "down" => Some(0x28),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        "," => Some(0xBC),
        "-" => Some(0xBD),
        "." => Some(0xBE),
        "/" => Some(0xBF),
        ";" => Some(0xBA),
        "'" => Some(0xDE),
        "[" => Some(0xDB),
        "\\" => Some(0xDC),
        "]" => Some(0xDD),
        "=" => Some(0xBB),
        _ => {
            let bytes = key.as_bytes();
            if bytes.len() == 1 {
                let c = bytes[0].to_ascii_uppercase();
                if c.is_ascii_alphabetic() {
                    return Some(c as u32);
                }
                if c.is_ascii_digit() {
                    return Some(c as u32);
                }
            }
            None
        }
    }
}

/// keymap 主键 → macOS ANSI Virtual KeyCode（`HIToolbox/Events.h`）。
#[allow(dead_code)]
fn mac_key_code(key: &str) -> Option<u32> {
    match key {
        "enter" => Some(0x24),
        "tab" => Some(0x30),
        "space" => Some(0x31),
        "backspace" => Some(0x33),
        "escape" => Some(0x35),
        "left" => Some(0x7B),
        "right" => Some(0x7C),
        "down" => Some(0x7D),
        "up" => Some(0x7E),
        "home" => Some(0x73),
        "end" => Some(0x77),
        "pageup" => Some(0x74),
        "pagedown" => Some(0x79),
        "," => Some(0x2B),
        "-" => Some(0x1B),
        "." => Some(0x2F),
        "/" => Some(0x2C),
        ";" => Some(0x29),
        "'" => Some(0x27),
        "[" => Some(0x21),
        "\\" => Some(0x2A),
        "]" => Some(0x1E),
        "=" => Some(0x18),
        "`" => Some(0x32),
        _ => {
            let bytes = key.as_bytes();
            if bytes.len() != 1 {
                return None;
            }
            match bytes[0].to_ascii_uppercase() {
                b'A' => Some(0x00),
                b'S' => Some(0x01),
                b'D' => Some(0x02),
                b'F' => Some(0x03),
                b'H' => Some(0x04),
                b'G' => Some(0x05),
                b'Z' => Some(0x06),
                b'X' => Some(0x07),
                b'C' => Some(0x08),
                b'V' => Some(0x09),
                b'B' => Some(0x0B),
                b'Q' => Some(0x0C),
                b'W' => Some(0x0D),
                b'E' => Some(0x0E),
                b'R' => Some(0x0F),
                b'Y' => Some(0x10),
                b'T' => Some(0x11),
                b'1' => Some(0x12),
                b'2' => Some(0x13),
                b'3' => Some(0x14),
                b'4' => Some(0x15),
                b'6' => Some(0x16),
                b'5' => Some(0x17),
                b'9' => Some(0x19),
                b'7' => Some(0x1A),
                b'8' => Some(0x1C),
                b'0' => Some(0x1D),
                b'O' => Some(0x1F),
                b'U' => Some(0x20),
                b'I' => Some(0x22),
                b'P' => Some(0x23),
                b'L' => Some(0x25),
                b'J' => Some(0x26),
                b'K' => Some(0x28),
                b'N' => Some(0x2D),
                b'M' => Some(0x2E),
                _ => None,
            }
        }
    }
}

#[cfg(target_os = "macos")]
type NativeRegistration = macos::MacHotkey;
#[cfg(target_os = "windows")]
type NativeRegistration = windows::Registration;
#[cfg(target_os = "linux")]
type NativeRegistration = x11::Registration;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
type NativeRegistration = ();

fn register(
    tx: Sender,
    token: Token,
    chord: NativeChord,
) -> Result<NativeRegistration, &'static str> {
    if let Some(reason) = unavailable_reason() {
        return Err(reason);
    }
    #[cfg(target_os = "macos")]
    let handle = macos::register(tx, token, chord.0, chord.1);
    #[cfg(target_os = "windows")]
    let handle = windows::register(tx, token, chord.0, chord.1);
    #[cfg(target_os = "linux")]
    let handle = x11::register(tx, token, chord.0, chord.1);
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let handle = {
        let _ = (tx, token, chord);
        None
    };
    handle.ok_or(FAILED)
}

#[derive(Default)]
struct Registrations<H> {
    entries: BTreeMap<NativeChord, (Token, H)>,
    next_token: Token,
}

impl<H> Registrations<H> {
    fn stage(
        &mut self,
        chords: impl IntoIterator<Item = NativeChord>,
        mut register: impl FnMut(Token, NativeChord) -> Result<H, &'static str>,
    ) -> Result<(), &'static str> {
        let mut staged = BTreeMap::new();
        for chord in chords {
            if self.entries.contains_key(&chord) || staged.contains_key(&chord) {
                continue;
            }
            self.next_token += 1;
            let token = self.next_token;
            staged.insert(chord, (token, register(token, chord)?));
        }
        self.entries.append(&mut staged);
        Ok(())
    }
}

pub(crate) struct Runtime {
    tx: Sender,
    disabled: bool,
    capture_window_open: bool,
    desired: Desired,
    registrations: Registrations<NativeRegistration>,
    errors: BTreeMap<Command, &'static str>,
}

impl gpui_kit::Global for Runtime {}

impl Runtime {
    fn desired(overrides: &BTreeMap<String, String>, capture: bool) -> Desired {
        crate::keymap::COMMANDS
            .iter()
            .filter(|spec| spec.is_system() && (spec.id != CAPTURE || capture))
            .filter_map(|spec| {
                let chord = crate::keymap::effective_chord_with(spec.id, overrides)?;
                let native = validated_platform_spec(&chord);
                Some((spec.id, native))
            })
            .collect()
    }

    pub(crate) fn new(tx: Sender, overrides: &BTreeMap<String, String>, capture: bool) -> Self {
        let disabled = std::env::var("FULLFOLD_NO_HOTKEY").as_deref() == Ok("1");
        let desired = Self::desired(overrides, capture);
        let mut runtime = Self {
            tx,
            disabled,
            capture_window_open: false,
            desired,
            registrations: Registrations {
                entries: BTreeMap::new(),
                next_token: 0,
            },
            errors: BTreeMap::new(),
        };
        let commands: Vec<_> = runtime
            .desired
            .keys()
            .copied()
            .filter(|id| *id != CAPTURE)
            .collect();
        for command in commands {
            runtime.register_desired(command);
        }
        runtime
    }

    fn register_desired(&mut self, command: Command) {
        if self.disabled {
            return;
        }
        let Some(&spec) = self.desired.get(command) else {
            return;
        };
        let result = spec.and_then(|chord| {
            if self.registrations.entries.contains_key(&chord) {
                return Err("全局热键存在冲突，请更换按键");
            }
            self.registrations.stage([chord], |token, chord| {
                register(self.tx.clone(), token, chord)
            })
        });
        if let Err(error) = result {
            self.errors.insert(command, error);
        }
    }

    pub(crate) fn set_capture_window_open(&mut self, open: bool) {
        if self.capture_window_open == open {
            return;
        }
        if open {
            self.register_desired(CAPTURE);
        } else if !self.errors.contains_key(CAPTURE)
            && let Some(Ok(chord)) = self.desired.get(CAPTURE)
        {
            self.registrations.entries.remove(chord);
        }
        if !open {
            self.errors.remove(CAPTURE);
        }
        self.capture_window_open = open;
    }

    pub(crate) fn reconfigure(
        &mut self,
        overrides: &BTreeMap<String, String>,
        capture: bool,
    ) -> Result<(), &'static str> {
        let desired = Self::desired(overrides, capture);
        let mut incoming = Vec::new();
        if !self.disabled {
            for (&command, &spec) in &desired {
                if self.desired.get(command) != Some(&spec) {
                    let chord = spec?;
                    if desired
                        .iter()
                        .any(|(&other, &value)| other != command && value == Ok(chord))
                    {
                        return Err("全局热键存在冲突，请更换按键");
                    }
                    if command != CAPTURE || self.capture_window_open {
                        incoming.push(chord);
                    }
                }
            }
        }
        self.registrations.stage(incoming, |token, chord| {
            register(self.tx.clone(), token, chord)
        })?;
        self.errors.retain(|command, _| {
            desired
                .get(command)
                .is_some_and(|spec| self.desired.get(command) == Some(spec))
        });
        self.registrations
            .entries
            .retain(|chord, _| desired.values().any(|value| *value == Ok(*chord)));
        self.desired = desired;
        Ok(())
    }

    pub(crate) fn registration_error(&self, command: &str) -> Option<&'static str> {
        self.errors.get(command).copied()
    }

    pub(crate) fn error(&self, command: &str) -> Option<&'static str> {
        if self.disabled {
            return Some("本次运行已停用全局热键");
        }
        self.errors
            .get(command)
            .copied()
            .or_else(unavailable_reason)
    }

    pub(crate) fn activated(&self, token: Token) -> Option<Command> {
        self.desired.iter().find_map(|(&id, spec)| {
            if (id == CAPTURE && !self.capture_window_open) || self.errors.contains_key(id) {
                return None;
            }
            let chord = spec.as_ref().ok()?;
            let (active, _) = self.registrations.entries.get(chord)?;
            (*active == token).then_some(id)
        })
    }
}

#[cfg(test)]
mod tests {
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
}

#[cfg(test)]
#[path = "../tests/unit/system_hotkey_safety_tests.rs"]
mod safety_tests;
