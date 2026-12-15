//! 全局捕获热键：独立线程注册系统级热键（默认 Ctrl+Alt+V / macOS 预留 ⌥⌘V），
//! 命中后经 async_channel 通知 UI。只负责唤醒，不碰剪贴板也不碰窗口：
//! 读取剪贴板与导入都在 UI 线程走现有管线，因此不抢焦点、不前置主窗口。
//!
//! 快捷键来自 `keymap` 的 `global.capture`（可自定义、跨平台 wire 和弦）；
//! macOS / Linux 的系统级实现由后续原生接入补齐，这里保留同一套 configure/reconfigure 接口。

#![cfg_attr(not(target_os = "windows"), allow(dead_code, unused_variables))]

use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, OnceLock};

use crate::keymap::Chord;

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

/// 把 keymap 和弦解析为（修饰键位, 虚拟键码）；不支持返回 None。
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

/// 默认热键（解析失败时兜底 Ctrl+Alt+V）。
fn effective_spec(chord_text: &str) -> (u32, u32) {
    Chord::parse(chord_text)
        .and_then(|chord| hotkey_spec(&chord))
        .unwrap_or((MOD_CONTROL | MOD_ALT, 0x56))
}

struct HotkeyHandle {
    #[cfg(target_os = "windows")]
    thread_id: std::sync::Arc<AtomicU64>,
    #[cfg(target_os = "windows")]
    join: Option<std::thread::JoinHandle<()>>,
}

impl HotkeyHandle {
    fn stop(mut self) {
        #[cfg(target_os = "windows")]
        {
            let id = self.thread_id.load(std::sync::atomic::Ordering::SeqCst);
            if id != 0 {
                unsafe extern "system" {
                    fn PostThreadMessageW(id: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
                }
                unsafe {
                    PostThreadMessageW(id as u32, 0x0012, 0, 0);
                }
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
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

#[cfg(not(target_os = "windows"))]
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
    let mut guard = runtime().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = guard.take() {
        if let Some(handle) = slot.handle {
            handle.stop();
        }
    }
    let handle = enabled.then(|| spawn_thread(tx.clone(), chord_text));
    if enabled || !chord_text.is_empty() {
        // 保留 tx 供后续设置页开关 / 改键实时重注册。
        *guard = Some(HotkeySlot { tx, handle });
    }
}

/// 运行期重新注册（设置里开关全局热键或自定义 `global.capture` 后立即生效）。
pub fn reconfigure(enabled: bool, chord_text: &str) {
    let mut guard = runtime().lock().unwrap_or_else(|e| e.into_inner());
    let Some(slot) = guard.as_mut() else {
        return;
    };
    if let Some(handle) = slot.handle.take() {
        handle.stop();
    }
    if enabled {
        slot.handle = Some(spawn_thread(slot.tx.clone(), chord_text));
    }
}

#[cfg(test)]
mod tests {
    use super::{hotkey_spec, vk_for_key, MOD_ALT, MOD_CONTROL, MOD_SHIFT};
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
}
