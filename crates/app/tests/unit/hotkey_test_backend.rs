//! 单测专用系统热键后端：在不动真实 Carbon/Win32/X11 的前提下，
//! 以线程本地占用集合模拟「被其它应用占用 → 释放 → 重试成功」与 Drop 释放。

use std::cell::RefCell;
use std::collections::BTreeSet;

use super::{FAILED, NativeChord, Token};

thread_local! {
    static OCCUPIED: RefCell<BTreeSet<NativeChord>> = RefCell::new(BTreeSet::new());
    static REGISTERED: RefCell<BTreeSet<NativeChord>> = RefCell::new(BTreeSet::new());
}

pub(super) struct TestRegistration {
    chord: NativeChord,
}

impl Drop for TestRegistration {
    fn drop(&mut self) {
        REGISTERED.with(|registered| {
            registered.borrow_mut().remove(&self.chord);
        });
    }
}

pub(super) fn register(
    _token: Token,
    chord: NativeChord,
) -> Result<TestRegistration, &'static str> {
    let occupied = OCCUPIED.with(|set| set.borrow().contains(&chord));
    let registered = REGISTERED.with(|set| set.borrow().contains(&chord));
    if occupied || registered {
        return Err(FAILED);
    }
    REGISTERED.with(|set| {
        set.borrow_mut().insert(chord);
    });
    Ok(TestRegistration { chord })
}

pub(super) fn occupy(chord: NativeChord) {
    OCCUPIED.with(|set| {
        set.borrow_mut().insert(chord);
    });
}

pub(super) fn release(chord: NativeChord) {
    OCCUPIED.with(|set| {
        set.borrow_mut().remove(&chord);
    });
}

pub(super) fn is_registered(chord: NativeChord) -> bool {
    REGISTERED.with(|set| set.borrow().contains(&chord))
}

pub(super) fn clear() {
    OCCUPIED.with(|set| set.borrow_mut().clear());
    REGISTERED.with(|set| set.borrow_mut().clear());
}
