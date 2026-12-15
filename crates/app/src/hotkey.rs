//! 全局捕获热键：按平台注册系统级热键（Windows 独立线程 / macOS 主线程 Carbon
//! `RegisterEventHotKey`），命中后经 async_channel 通知 UI。只负责唤醒，不碰剪贴板也不碰窗口：
//! 读取剪贴板与导入都在 UI 线程走现有管线，因此不抢焦点、不前置主窗口。
//!
//! 快捷键来自 `keymap` 的 `global.capture`（可自定义、跨平台 wire 和弦）；Linux / wasm
//! 保持同一套 configure/reconfigure 接口但不注册系统热键。

#![cfg_attr(not(target_os = "windows"), allow(dead_code, unused_variables))]

#[cfg(target_os = "windows")]
use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, OnceLock};

use crate::keymap::Chord;

#[cfg(target_os = "macos")]
#[path = "hotkey_macos.rs"]
mod macos;

#[derive(Debug, Clone, Copy)]
pub enum HotkeyEvent {
    /// 注册结果；false = 被占用或注册失败。
    Registered(bool),
    /// 热键被按下。
    Pressed,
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
    if mods == 0 {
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
    if cfg!(target_os = "macos") {
        mac_hotkey_spec(chord)
    } else {
        hotkey_spec(chord)
    }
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

/// 默认热键（解析失败时兜底 Windows Ctrl+Alt+V）。
fn effective_spec(chord_text: &str) -> (u32, u32) {
    Chord::parse(chord_text)
        .and_then(|chord| hotkey_spec(&chord))
        .unwrap_or((MOD_CONTROL | MOD_ALT, 0x56))
}

/// macOS 默认热键（解析失败时兜底 ⌥⌘V）。
#[allow(dead_code)]
fn effective_mac_spec(chord_text: &str) -> (u32, u32) {
    Chord::parse(chord_text)
        .and_then(|chord| mac_hotkey_spec(&chord))
        .unwrap_or((MAC_MOD_CMD | MAC_MOD_OPTION, 0x09))
}

struct HotkeyHandle {
    #[cfg(target_os = "windows")]
    thread_id: std::sync::Arc<AtomicU64>,
    #[cfg(target_os = "windows")]
    join: Option<std::thread::JoinHandle<()>>,
    #[cfg(target_os = "macos")]
    mac: Option<macos::MacHotkey>,
}

impl HotkeyHandle {
    fn stop(self) {
        #[cfg(target_os = "windows")]
        {
            let mut this = self;
            let id = this.thread_id.load(std::sync::atomic::Ordering::SeqCst);
            if id != 0 {
                unsafe extern "system" {
                    fn PostThreadMessageW(id: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
                }
                unsafe {
                    PostThreadMessageW(id as u32, 0x0012, 0, 0);
                }
            }
            if let Some(join) = this.join.take() {
                let _ = join.join();
            }
        }
        #[cfg(target_os = "macos")]
        {
            // 释放 `MacHotkey` 会在主线程同步执行 `UnregisterEventHotKey`。
            drop(self.mac);
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            let _ = self;
        }
    }
}

#[cfg(target_os = "windows")]
fn spawn_thread(tx: async_channel::Sender<HotkeyEvent>, chord_text: &str) -> HotkeyHandle {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    const MOD_NOREPEAT: u32 = 0x4000;
    const WM_HOTKEY: u32 = 0x0312;

    unsafe extern "system" {
        fn RegisterHotKey(hwnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
        fn GetMessageW(lpmsg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
        fn GetCurrentThreadId() -> u32;
    }

    let (mods, vk) = effective_spec(chord_text);
    let thread_id = Arc::new(AtomicU64::new(0));
    let thread_id_in = thread_id.clone();
    let join = std::thread::Builder::new()
        .name("fullfold-hotkey".into())
        .spawn(move || unsafe {
            thread_id_in.store(GetCurrentThreadId() as u64, Ordering::SeqCst);
            let ok = RegisterHotKey(0, 1, mods | MOD_NOREPEAT, vk) != 0;
            let _ = tx.send_blocking(HotkeyEvent::Registered(ok));
            if !ok {
                return;
            }
            let mut msg: Msg = std::mem::zeroed();
            loop {
                let r = GetMessageW(&mut msg, 0, 0, 0);
                if r <= 0 {
                    break;
                }
                if msg.message == WM_HOTKEY {
                    let _ = tx.send_blocking(HotkeyEvent::Pressed);
                }
            }
            UnregisterHotKey(0, 1);
        })
        .ok();
    HotkeyHandle {
        thread_id,
        join,
    }
}

#[cfg(target_os = "macos")]
fn spawn_thread(tx: async_channel::Sender<HotkeyEvent>, chord_text: &str) -> HotkeyHandle {
    let (mods, key_code) = effective_mac_spec(chord_text);
    HotkeyHandle {
        mac: macos::register(tx, mods, key_code),
    }
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn spawn_thread(_tx: async_channel::Sender<HotkeyEvent>, _chord_text: &str) -> HotkeyHandle {
    HotkeyHandle {}
}

struct HotkeySlot {
    tx: async_channel::Sender<HotkeyEvent>,
    handle: Option<HotkeyHandle>,
}

static RUNTIME: OnceLock<Mutex<Option<HotkeySlot>>> = OnceLock::new();

fn runtime() -> &'static Mutex<Option<HotkeySlot>> {
    RUNTIME.get_or_init(|| Mutex::new(None))
}

/// 启动时首次配置：保存通知通道，并按开关与当前和弦注册系统热键。
pub fn configure(tx: async_channel::Sender<HotkeyEvent>, enabled: bool, chord_text: &str) {
    let previous = {
        let mut guard = runtime().lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    };
    if let Some(slot) = previous {
        if let Some(handle) = slot.handle {
            handle.stop();
        }
    }
    let handle = enabled.then(|| spawn_thread(tx.clone(), chord_text));
    let mut pending = if enabled || !chord_text.is_empty() {
        // 保留 tx 供后续设置页开关 / 改键实时重注册。
        Some(HotkeySlot { tx, handle })
    } else {
        None
    };
    // 锁外停止被并发替换的旧实例，避免主线程同步注销时反持锁死锁。
    let displaced = {
        let mut guard = runtime().lock().unwrap_or_else(|e| e.into_inner());
        pending.take().and_then(|slot| guard.replace(slot))
    };
    if let Some(slot) = displaced {
        if let Some(handle) = slot.handle {
            handle.stop();
        }
    }
}

/// 运行期重新注册（设置里开关全局热键或自定义 `global.capture` 后立即生效）。
pub fn reconfigure(enabled: bool, chord_text: &str) {
    let (tx, old_handle) = {
        let mut guard = runtime().lock().unwrap_or_else(|e| e.into_inner());
        let Some(slot) = guard.as_mut() else {
            return;
        };
        (slot.tx.clone(), slot.handle.take())
    };
    if let Some(handle) = old_handle {
        handle.stop();
    }
    let mut pending = enabled.then(|| spawn_thread(tx, chord_text));
    let stale = {
        let mut guard = runtime().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = guard.as_mut() {
            std::mem::replace(&mut slot.handle, pending.take())
        } else {
            None
        }
    };
    if let Some(handle) = pending.or(stale) {
        handle.stop();
    }
}

/// 应用退出时注销并释放系统热键，避免残留注册。
pub fn shutdown() {
    let slot = {
        let mut guard = runtime().lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    };
    if let Some(slot) = slot {
        if let Some(handle) = slot.handle {
            handle.stop();
        }
    }
    #[cfg(target_os = "macos")]
    macos::clear_sender();
}

#[cfg(test)]
mod tests {
    use super::{
        hotkey_spec, mac_hotkey_spec, mac_key_code, mac_modifiers, platform_hotkey_spec, vk_for_key,
        MAC_MOD_CMD, MAC_MOD_CONTROL, MAC_MOD_OPTION, MAC_MOD_SHIFT, MOD_ALT, MOD_CONTROL,
        MOD_SHIFT,
    };
    use crate::keymap::Chord;

    #[test]
    fn parses_modifier_combo_to_windows_hotkey_spec() {
        let chord = Chord::parse("mod+alt+v").unwrap();
        assert_eq!(hotkey_spec(&chord), Some((MOD_CONTROL | MOD_ALT, 0x56)));
        let ctrl_shift = Chord::parse("ctrl+shift+k").unwrap();
        assert_eq!(hotkey_spec(&ctrl_shift), Some((MOD_CONTROL | MOD_SHIFT, 0x4B)));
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
        assert_ne!(mac_modifiers(&cmd_k), mac_modifiers(&ctrl_k), "⌘ 与 ⌃ 不得混为一位");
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
        #[cfg(not(target_os = "macos"))]
        assert_eq!(resolved, hotkey_spec(&chord).unwrap());
    }
}
