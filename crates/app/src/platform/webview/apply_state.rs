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
                if !desired_visible {
                    // 隐藏（遮挡/弹窗/裁剪）后绝不让键盘焦点留在不可见 WebView；
                    // 重显时不自动抢回焦点，用户点击页面内部自然获焦。
                    let _ = live.focus_parent();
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

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::apply_layer_state;
    use crate::platform::webview::{
        AppliedState, FreezeOutcome, NativeWebView, SnapshotFrame, SnapshotHost, SnapshotState,
    };

    #[derive(Clone, Default)]
    struct Log {
        visible: Rc<Cell<Option<bool>>>,
        focus_parent: Rc<Cell<u32>>,
        focus_webview: Rc<Cell<u32>>,
        loads: Rc<RefCell<Vec<String>>>,
        dropped: Rc<Cell<u32>>,
    }

    struct MockLive {
        log: Log,
    }

    impl Drop for MockLive {
        fn drop(&mut self) {
            self.log.dropped.set(self.log.dropped.get() + 1);
        }
    }

    impl NativeWebView for MockLive {
        fn set_rect(&self, _: (f64, f64), _: (f64, f64), _: f32) -> Result<(), String> {
            Ok(())
        }
        fn set_clip_rects(&self, _: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String> {
            Ok(())
        }
        fn set_visible(&self, visible: bool) -> Result<(), String> {
            self.log.visible.set(Some(visible));
            Ok(())
        }
        fn focus_parent(&self) -> Result<(), String> {
            self.log.focus_parent.set(self.log.focus_parent.get() + 1);
            Ok(())
        }
        fn focus_webview(&self) -> Result<(), String> {
            self.log.focus_webview.set(self.log.focus_webview.get() + 1);
            Ok(())
        }
        fn load(&self, url: &str) -> Result<(), String> {
            self.log.loads.borrow_mut().push(url.to_string());
            Ok(())
        }
        fn eval(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn capture_snapshot(
            &self,
        ) -> Option<(
            async_channel::Sender<FreezeOutcome>,
            async_channel::Receiver<FreezeOutcome>,
        )> {
            None
        }
    }

    fn host_with_live(log: &Log) -> SnapshotHost {
        let mut host = SnapshotHost::new();
        host.state = SnapshotState::Ready;
        host.mounted_item = Some("item_1".into());
        host.live = Some(Box::new(MockLive { log: log.clone() }));
        host
    }

    #[test]
    fn hide_returns_focus_and_show_never_steals_it_back() {
        let log = Log::default();
        let live = MockLive { log: log.clone() };
        let mut applied = AppliedState::default();
        let frame = SnapshotFrame { mode_snapshot: true, destroy: false, ..Default::default() };
        let physical = (0, 0, 640, 480);
        apply_layer_state(&live, &mut applied, &frame, physical, 1.0, false);
        assert_eq!(log.visible.get(), Some(false));
        assert_eq!(log.focus_parent.get(), 1);
        apply_layer_state(&live, &mut applied, &frame, physical, 1.0, true);
        assert_eq!(log.visible.get(), Some(true));
        assert_eq!(log.focus_parent.get(), 1);
        assert_eq!(log.focus_webview.get(), 0, "重新显示不得自动抢回焦点");
        apply_layer_state(&live, &mut applied, &frame, physical, 1.0, false);
        assert_eq!(log.focus_parent.get(), 2, "再次隐藏继续归还焦点");
        assert_eq!(log.focus_webview.get(), 0);
    }

    #[test]
    fn suspend_returns_focus_once_and_never_focuses_webview() {
        let log = Log::default();
        let mut host = host_with_live(&log);
        let frame = SnapshotFrame { destroy: false, ..Default::default() };
        host.sync(&frame);
        assert_eq!(log.visible.get(), Some(false));
        assert_eq!(log.focus_parent.get(), 1);
        assert_eq!(log.focus_webview.get(), 0);
        assert_eq!(log.loads.borrow().as_slice(), ["about:blank"]);
        assert!(host.sheltered);
        host.sync(&frame);
        assert_eq!(log.focus_parent.get(), 1, "重复挂起保持幂等");
        assert_eq!(log.focus_webview.get(), 0);
    }

    #[test]
    fn occluded_hide_returns_focus_and_reveal_does_not_focus_webview() {
        let log = Log::default();
        let mut host = host_with_live(&log);
        let mut frame = SnapshotFrame {
            mode_snapshot: true,
            destroy: false,
            item_id: "item_1".into(),
            size: (640.0, 480.0),
            scale: 1.0,
            ..Default::default()
        };
        host.sync(&frame);
        assert_eq!(log.visible.get(), Some(true));
        assert_eq!(log.focus_parent.get(), 0);
        frame.occluded = true;
        host.sync(&frame);
        assert_eq!(log.visible.get(), Some(false));
        assert_eq!(log.focus_parent.get(), 1, "遮挡隐藏必须归还焦点");
        frame.occluded = false;
        host.sync(&frame);
        assert_eq!(log.visible.get(), Some(true));
        assert_eq!(log.focus_parent.get(), 1);
        assert_eq!(log.focus_webview.get(), 0, "解除遮挡重显不得自动抢焦点");
    }

    #[test]
    fn destroy_returns_focus_before_dropping_live_and_is_idempotent() {
        let log = Log::default();
        let mut host = host_with_live(&log);
        host.sync(&SnapshotFrame { destroy: true, ..Default::default() });
        assert_eq!(log.focus_parent.get(), 1);
        assert_eq!(log.dropped.get(), 1);
        assert_eq!(log.focus_webview.get(), 0);
        host.destroy();
        assert_eq!(log.focus_parent.get(), 1, "无 live 销毁不重复操作");
        assert_eq!(log.dropped.get(), 1);
    }
}
