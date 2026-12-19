use super::{
    export_ribbon_layout, export_ribbon_on_hover, export_ribbon_on_leave_timer,
    export_ribbon_on_select, export_ribbon_tooltip,
};
use crate::motion::{Curve, Tween, EXPORT_RIBBON_FOLD_DELAY_MS, EXPORT_RIBBON_SLIDE_MS};
use std::time::Duration;
use web_time::Instant;

#[test]
fn export_ribbon_layout_and_continuous_retarget() {
    let (w_c0, xs_c0) = export_ribbon_layout(0, false);
    assert_eq!((w_c0, xs_c0), (101.0, [0.0, 38.0, 65.0]));
    let (w_c1, xs_c1) = export_ribbon_layout(1, false);
    assert_eq!((w_c1, xs_c1), (101.0, [0.0, 27.0, 65.0]));
    let (w_c2, xs_c2) = export_ribbon_layout(2, false);
    assert_eq!((w_c2, xs_c2), (90.0, [0.0, 27.0, 54.0]));
    let (w_e, xs_e) = export_ribbon_layout(1, true);
    assert_eq!((w_e, xs_e), (122.0, [0.0, 43.0, 86.0]));

    // 验证 Curve::ExportRibbon 边界与单调性，以及中途反向/切换目标时连续无跳变。
    let t0 = Instant::now();
    let mut tw = Tween::new(xs_c0[2]);
    tw.retarget(xs_e[2], EXPORT_RIBBON_SLIDE_MS, Curve::ExportRibbon, t0);
    let t_mid = t0 + Duration::from_millis(80);
    let mid_val = tw.value(t_mid);
    assert!(mid_val > xs_c0[2] && mid_val < xs_e[2], "mid_val={mid_val}");
    // 80ms 时快速切换/折返：新起点必须等于当前显示值 mid_val，不能跳变。
    tw.retarget(xs_c2[2], EXPORT_RIBBON_SLIDE_MS, Curve::ExportRibbon, t_mid);
    assert!((tw.value(t_mid) - mid_val).abs() < 1e-4);
    let t_end = t_mid + Duration::from_millis(220);
    assert!((tw.value(t_end) - xs_c2[2]).abs() < 1e-4);
    assert!(tw.done(t_end));
    // 减少动态效果：jump 立即落位。
    tw.jump(xs_e[2]);
    assert_eq!(tw.value(t_end), xs_e[2]);
}

#[::core::prelude::v1::test]
fn export_ribbon_delay_cancel_lock_tooltip_and_retarget_linkage() {
    assert_eq!(EXPORT_RIBBON_FOLD_DELAY_MS, 140);
    let (mut open, mut locked, mut seq) = (false, false, 0u64);
    // 移入展开并触发重设。
    let (retarget, timer) = export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, true);
    assert!(retarget && open && !locked && timer.is_none());
    // 展开且悬停时显示名称提示，坐标随当前插值 X。
    assert_eq!(export_ribbon_tooltip(true, false, 40.0, 0.5, "Obsidian"), Some((58.0, "Obsidian")));
    assert_eq!(export_ribbon_tooltip(false, false, 40.0, 0.5, "Obsidian"), None);
    assert_eq!(export_ribbon_tooltip(true, true, 40.0, 0.5, "Obsidian"), None);
    // 移出生成 140ms 延迟代次，但暂不立即收起。
    let (retarget, timer1) = export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, false);
    assert!(!retarget && open && timer1.is_some());
    // 快速折返移入：代次递增，旧 timer1 到期被忽略（取消延迟）。
    let (_, timer_reenter) = export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, true);
    assert!(timer_reenter.is_none() && open);
    assert!(!export_ribbon_on_leave_timer(&mut open, seq, timer1.unwrap()));
    assert!(open);
    // 再次移出并到期：代次匹配，真正收起。
    let (_, timer2) = export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, false);
    assert!(export_ribbon_on_leave_timer(&mut open, seq, timer2.unwrap()));
    assert!(!open);
    // 展开后点击选中：立即收起并锁定，且作废旧延迟；光标停留在轨内不再撑开。
    export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, true);
    let (_, stale) = export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, false);
    export_ribbon_on_select(&mut open, &mut locked, &mut seq);
    assert!(!open && locked);
    assert!(!export_ribbon_on_leave_timer(&mut open, seq, stale.unwrap()));
    let (retarget_locked, _) = export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, true);
    assert!(!retarget_locked && !open && locked);
    // 移出解锁后可再次展开。
    export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, false);
    assert!(!locked);
    let (retarget_again, _) = export_ribbon_on_hover(&mut open, &mut locked, &mut seq, false, true);
    assert!(retarget_again && open);
}
