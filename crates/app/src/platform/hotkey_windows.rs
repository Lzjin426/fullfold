use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT,
};

use super::{MOD_SHIFT, Press, Sender, Token};

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterHotKey(hwnd: isize, id: i32, modifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
}

pub(super) struct Registration {
    thread_id: u32,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        // The ready handshake guarantees the message queue exists.
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(worker) = self.worker.take() {
            if posted.is_ok() || worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

pub(super) fn register(tx: Sender, token: Token, mods: u32, key: u32) -> Option<Registration> {
    if super::shift_is_typing(
        mods == MOD_SHIFT,
        matches!(key, 0x20 | 0x30..=0x39 | 0x41..=0x5a | 0xba..=0xbf | 0xdb..=0xde),
    ) {
        return None;
    }
    const ID: i32 = 1;
    const MOD_NOREPEAT: u32 = 0x4000;
    let (ready_tx, ready_rx) = mpsc::sync_channel(0);
    let worker = std::thread::Builder::new()
        .name("fullfold-hotkey".into())
        .spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            if RegisterHotKey(0, ID, mods | MOD_NOREPEAT, key) == 0 {
                return;
            }
            if ready_tx.send(GetCurrentThreadId()).is_ok() {
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    if msg.message == WM_HOTKEY {
                        let _ = tx.try_send(Press::new(token));
                    }
                }
            }
            UnregisterHotKey(0, ID);
        })
        .ok()?;
    let thread_id = ready_rx.recv().ok()?;
    Some(Registration {
        thread_id,
        worker: Some(worker),
    })
}
