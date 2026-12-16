use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::thread::JoinHandle;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
use x11rb::rust_connection::RustConnection;

use super::{Chord, Press, Sender, Token};

pub(super) fn spec(chord: &Chord) -> Option<(u32, u32)> {
    let mut modifiers = ModMask::default();
    if chord.mod_key || chord.ctrl {
        modifiers |= ModMask::CONTROL;
    }
    if chord.alt {
        modifiers |= ModMask::M1;
    }
    if chord.shift {
        modifiers |= ModMask::SHIFT;
    }
    if modifiers == ModMask::default() || super::unsafe_shift_chord(chord) {
        return None;
    }
    let sym = match chord.key.as_str() {
        "enter" => 0xff0d,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "escape" => 0xff1b,
        "space" => 0x20,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        key if key.len() == 1 && !key.as_bytes()[0].is_ascii_control() => key.as_bytes()[0].into(),
        _ => return None,
    };
    Some((modifiers.into(), sym))
}

pub(super) struct Registration {
    stop: UnixStream,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.stop.shutdown(std::net::Shutdown::Both);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(super) fn register(tx: Sender, token: Token, mods: u32, keysym: u32) -> Option<Registration> {
    if super::shift_is_typing(
        mods == u32::from(ModMask::SHIFT),
        (0x20..=0x7e).contains(&keysym),
    ) {
        return None;
    }
    let (conn, _) = x11rb::connect(None).ok()?;
    let setup = conn.setup();
    let min = setup.min_keycode;
    let mapping = conn
        .get_keyboard_mapping(min, setup.max_keycode - min + 1)
        .ok()?
        .reply()
        .ok()?;
    let per_key = usize::from(mapping.keysyms_per_keycode);
    if per_key == 0 {
        return None;
    }
    let key = mapping
        .keysyms
        .chunks(per_key)
        .position(|syms| syms.first() == Some(&keysym))? as u8
        + min;

    let numlock = mapping
        .keysyms
        .chunks(per_key)
        .position(|syms| syms.contains(&0xff7f))
        .map(|n| n as u8 + min);
    let mut num_mask = ModMask::default();
    if let Some(numlock) = numlock {
        let reply = conn.get_modifier_mapping().ok()?.reply().ok()?;
        let per_modifier = usize::from(reply.keycodes_per_modifier());
        if per_modifier != 0 {
            for (index, keys) in reply.keycodes.chunks(per_modifier).enumerate() {
                if keys.contains(&numlock) {
                    num_mask |= ModMask::from(1u16 << index);
                }
            }
        }
    }
    let mods = ModMask::from(mods as u16);
    for screen in &setup.roots {
        for locks in [
            ModMask::default(),
            ModMask::LOCK,
            num_mask,
            ModMask::LOCK | num_mask,
        ] {
            // A failed grab drops this connection and every grab staged on it.
            conn.grab_key(
                false,
                screen.root,
                mods | locks,
                key,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .ok()?
            .check()
            .ok()?;
        }
    }
    let (stop, wake) = UnixStream::pair().ok()?;
    let worker = std::thread::Builder::new()
        .name("fullfold-hotkey".into())
        .spawn(move || listen(conn, wake, tx, token, key))
        .ok()?;
    Some(Registration {
        stop,
        worker: Some(worker),
    })
}

fn listen(conn: RustConnection, stop: UnixStream, tx: Sender, token: Token, key: u8) {
    let mut fds = [
        libc::pollfd {
            fd: stop.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: conn.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let mut last_release = None;
    loop {
        match conn.poll_for_event() {
            Ok(Some(Event::KeyPress(event))) if event.detail == key => {
                // Core X11 autorepeat sends release/press events with an identical time.
                if last_release != Some(event.time) {
                    let _ = tx.try_send(Press {
                        token,
                        x11_time: Some(event.time),
                    });
                }
            }
            Ok(Some(Event::KeyRelease(event))) if event.detail == key => {
                last_release = Some(event.time);
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                let result = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) };
                if result < 0
                    && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                {
                    continue;
                }
                if result <= 0 || fds[0].revents != 0 || fds[1].revents != libc::POLLIN {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}
