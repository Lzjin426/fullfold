//! 全局捕获热键：独立线程 RegisterHotKey(Ctrl+Alt+V)，命中后经 async_channel 通知 UI。
//!
//! 只负责唤醒，不碰剪贴板也不碰窗口：读取剪贴板与导入都在 UI 线程走现有管线，
//! 因此不会抢焦点、不会前置主窗口。

#[derive(Debug, Clone, Copy)]
pub enum HotkeyEvent {
    /// 启动时注册结果；false = 被占用或注册失败。
    Registered(bool),
    /// 热键被按下。
    Pressed,
}

#[cfg(target_os = "windows")]
pub fn spawn(tx: async_channel::Sender<HotkeyEvent>) {
    use std::ffi::c_void;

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

    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_NOREPEAT: u32 = 0x4000;
    const WM_HOTKEY: u32 = 0x0312;
    const VK_V: u32 = 0x56;

    unsafe extern "system" {
        fn RegisterHotKey(hwnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn GetMessageW(lpmsg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
        fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
    }

    let _ = std::thread::Builder::new()
        .name("fullfold-hotkey".into())
        .spawn(move || unsafe {
            let ok = RegisterHotKey(0, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_V) != 0;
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
        });
}

#[cfg(not(target_os = "windows"))]
pub fn spawn(_tx: async_channel::Sender<HotkeyEvent>) {}
