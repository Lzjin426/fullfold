//! 网页版缩略图分帧加载闸门的纯函数测试（不触碰 GPUI / GPU）。
//!
//! 快滚时每帧只放行固定数量的新缩略图；命中缓存的卡片永远零延迟、
//! 不占配额，未被放行的请求记 `deferred` 让渲染结束处再要一帧。

use crate::state::models::{
    THUMB_LOADS_PER_FRAME, ThumbFrameGate, WEB_THUMB_LOADS_PER_FRAME,
};

#[::core::prelude::v1::test]
fn new_loads_are_capped_per_frame() {
    let mut gate = ThumbFrameGate::default();
    assert!(gate.admit(false, 3));
    assert!(gate.admit(false, 3));
    assert!(gate.admit(false, 3));
    assert!(!gate.admit(false, 3), "第 4 张新图必须延到下一帧");
    assert!(gate.deferred, "被推迟的帧要请求下一帧继续加载");

    gate.reset();
    assert!(!gate.deferred);
    assert!(gate.admit(false, 3), "新的一帧重新获得完整配额");
}

#[::core::prelude::v1::test]
fn cache_hits_never_consume_quota() {
    let mut gate = ThumbFrameGate::default();
    for _ in 0..50 {
        assert!(gate.admit(true, 3), "命中缓存必须零延迟放行");
    }
    assert!(!gate.deferred, "命中缓存不应触发补帧");

    assert!(gate.admit(false, 3));
    assert!(gate.admit(false, 3));
    assert!(gate.admit(false, 3));
    assert!(!gate.admit(false, 3));
}

#[::core::prelude::v1::test]
fn quota_matches_platform() {
    assert_eq!(WEB_THUMB_LOADS_PER_FRAME, 3);
    #[cfg(target_family = "wasm")]
    assert_eq!(THUMB_LOADS_PER_FRAME, 3);
    #[cfg(not(target_family = "wasm"))]
    assert_eq!(THUMB_LOADS_PER_FRAME, usize::MAX);
}
