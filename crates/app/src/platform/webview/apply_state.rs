//! 原生 WebView 尺寸 / 裁剪 / 可见性下发：仅成功调用才提交 applied 状态。

use super::freeze::{AppliedState, local_clip_rects};
use super::protocol::trace;
use super::{NativeWebView, SnapshotFrame};

pub(super) fn apply_layer_state(
    live: &dyn NativeWebView,
    applied: &mut AppliedState,
    frame: &SnapshotFrame,
    physical: (i32, i32, u32, u32),
    safe_scale: f32,
    effective_visible: bool,
    focus_return_pending: &mut bool,
) {
    let (set_rect, _) = applied.plan(physical, effective_visible);
    let mut native_apply_failed = false;
    if set_rect {
        let s = safe_scale as f64;
        let rect = (
            physical.0 as f64 / s,
            physical.1 as f64 / s,
            physical.2 as f64 / s,
            physical.3 as f64 / s,
        );
        match live.set_rect((rect.0, rect.1), (rect.2, rect.3), safe_scale) {
            Ok(()) => applied.commit_rect(physical),
            Err(error) => {
                trace(format!("set_rect failed: {error}"));
                native_apply_failed = true;
            }
        }
    }
    let target_clip = frame
        .clip_rects
        .as_deref()
        .and_then(|rects| local_clip_rects(physical, rects, safe_scale));
    if applied.plan_clip(target_clip.clone()) {
        match live.set_clip_rects(target_clip.as_deref()) {
            Ok(()) => applied.commit_clip(target_clip.clone()),
            Err(error) => {
                trace(format!("set_clip_rects failed: {error}"));
                native_apply_failed = true;
            }
        }
    }
    // 位置/裁剪下发失败时本帧先安全隐藏；未提交的状态让下一帧自动重试。
    let desired_visible = effective_visible && !native_apply_failed;
    let (_, set_visible) = applied.plan(physical, desired_visible);
    if set_visible {
        trace(format!(
            "set_visible({desired_visible}) occluded={} native_failed={native_apply_failed}",
            frame.occluded
        ));
        match live.set_visible(desired_visible) {
            Ok(()) => {
                applied.commit_visible(desired_visible);
                if !desired_visible && frame.release_focus {
                    let _ = live.focus_parent();
                    *focus_return_pending = true;
                } else if desired_visible && *focus_return_pending {
                    *focus_return_pending = false;
                    let _ = live.focus_webview();
                }
            }
            Err(error) => {
                trace(format!("set_visible({desired_visible}) failed: {error}"));
                if desired_visible {
                    // 显示失败时尝试显式隐藏，随后清空记录保证下一帧全量重试。
                    let _ = live.set_visible(false);
                }
                applied.reset();
            }
        }
    }
}
