//! 后台冷缓存收缩计时状态机回归（挂载于 `state/library.rs`）。

use super::*;

#[::core::prelude::v1::test]
fn shrink_triggers_only_after_30_seconds_in_background() {
    let t0 = Instant::now();
    let mut state = ColdShrinkState::new();
    assert!(!state.should_shrink(t0));
    let generation = state
        .on_inactive(t0)
        .expect("首次失焦应启动一次后台计时");
    // 29.999 秒：尚未到期。
    assert!(!state.should_shrink(t0 + Duration::from_millis(29_999)));
    assert!(!state.complete_if_due(generation, t0 + Duration::from_millis(29_999)));
    // 满 30 秒：触发一次并消费本次后台态。
    assert!(state.should_shrink(t0 + COLD_SHRINK_DELAY));
    assert!(state.complete_if_due(generation, t0 + COLD_SHRINK_DELAY));
    assert!(!state.complete_if_due(generation, t0 + COLD_SHRINK_DELAY));
    assert!(!state.should_shrink(t0 + Duration::from_secs(120)));
    // 后台期间重复事件不重置计时，也不重复派发。
    let g2 = state.on_inactive(t0 + Duration::from_secs(5)).unwrap();
    assert!(state.on_inactive(t0 + Duration::from_secs(10)).is_none());
    assert!(state.complete_if_due(g2, t0 + Duration::from_secs(35)));
}

#[::core::prelude::v1::test]
fn returning_to_foreground_cancels_pending_shrink() {
    let t0 = Instant::now();
    let mut state = ColdShrinkState::new();
    let generation = state.on_inactive(t0).unwrap();
    // 20 秒后回到前台：取消定时，旧任务即使迟到也不得收缩。
    state.on_active();
    assert!(!state.should_shrink(t0 + Duration::from_secs(30)));
    assert!(!state.complete_if_due(generation, t0 + Duration::from_secs(31)));
    assert!(!state.should_shrink(t0 + Duration::from_secs(60)));

    // 再次进入后台重新从 30 秒起算，旧代际作废。
    let g2 = state.on_inactive(t0 + Duration::from_secs(60)).unwrap();
    assert_ne!(g2, generation);
    assert!(!state.complete_if_due(generation, t0 + Duration::from_secs(91)));
    assert!(!state.complete_if_due(g2, t0 + Duration::from_secs(89)));
    assert!(state.complete_if_due(g2, t0 + Duration::from_secs(90)));
}
