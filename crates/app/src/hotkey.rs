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

#[cfg(test)]
#[path = "../tests/unit/hotkey_test_backend.rs"]
mod test_backend;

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
pub(crate) const FAILED: &str = "系统未能注册该全局热键，原设置已保留";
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

#[cfg(test)]
type NativeRegistration = test_backend::TestRegistration;
#[cfg(all(not(test), target_os = "macos"))]
type NativeRegistration = macos::MacHotkey;
#[cfg(all(not(test), target_os = "windows"))]
type NativeRegistration = windows::Registration;
#[cfg(all(not(test), target_os = "linux"))]
type NativeRegistration = x11::Registration;
#[cfg(all(not(test), not(any(target_os = "macos", target_os = "windows", target_os = "linux"))))]
type NativeRegistration = ();

fn register(
    tx: Sender,
    token: Token,
    chord: NativeChord,
) -> Result<NativeRegistration, &'static str> {
    #[cfg(test)]
    {
        let _ = tx;
        return test_backend::register(token, chord);
    }
    #[cfg(not(test))]
    {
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
        match result {
            Ok(()) => {
                self.errors.remove(command);
            }
            Err(error) => {
                self.errors.insert(command, error);
            }
        }
    }

    /// 能否用「重试」原位重试该热键：只有原生注册失败（通常为被其它应用占用）可重试；
    /// 非法组合键或键位内部冲突需要改键，不提供无效重试。
    pub(crate) fn can_retry(&self, command: &str) -> bool {
        !self.disabled && self.errors.get(command) == Some(&FAILED)
    }

    /// 原位重试注册：占用释放后无需重启，成功会清除对应行的占用提示。
    pub(crate) fn retry(&mut self, command: Command) -> Result<(), &'static str> {
        if self.disabled {
            return Err("本次运行已停用全局热键");
        }
        let Some(&spec) = self.desired.get(command) else { return Err(FAILED); };
        if let Ok(chord) = spec {
            if self
                .desired
                .iter()
                .any(|(&other, &value)| other != command && value == Ok(chord))
            {
                self.errors.insert(command, "全局热键存在冲突，请更换按键");
                return Err("全局热键存在冲突，请更换按键");
            }
            if self.registrations.entries.contains_key(&chord) {
                self.errors.remove(command);
                return Ok(());
            }
        }
        self.register_desired(command);
        match self.errors.get(command) {
            Some(error) => Err(*error),
            None => Ok(()),
        }
    }

    /// 开关全局捕获热键：开启时即使暂时被占用也保留期望绑定并记录错误，
    /// 让设置行展示占用提示与「重试」入口；关闭时释放已注册热键并清掉错误。
    pub(crate) fn set_capture_enabled(
        &mut self,
        overrides: &BTreeMap<String, String>,
        enabled: bool,
    ) {
        if enabled {
            match crate::keymap::effective_chord_with(CAPTURE, overrides) {
                Some(chord) => {
                    self.desired.insert(CAPTURE, validated_platform_spec(&chord));
                }
                None => {
                    self.desired.remove(CAPTURE);
                    self.errors.remove(CAPTURE);
                }
            }
            if self.capture_window_open {
                let _ = self.retry(CAPTURE);
            }
            return;
        }
        if let Some(Ok(chord)) = self.desired.remove(CAPTURE)
            && !self.errors.contains_key(CAPTURE)
        {
            self.registrations.entries.remove(&chord);
        }
        self.errors.remove(CAPTURE);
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
#[path = "../tests/unit/hotkey_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/system_hotkey_safety_tests.rs"]
mod safety_tests;
