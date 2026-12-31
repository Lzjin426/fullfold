//! 将 `SnapshotFrame` 差量下发给当前原生 WebView。
//!
//! 几何全部落在 native surface bounds 上（由合成器裁剪到可见交集），播放页只额外
//! 下发页面内偏移（滚动裁剪）与缩放，不再维护「多个裁剪矩形组成的洞」。

use super::state::note_apply_failure;
use super::webview_applied::AppliedState;
use super::{NativeWebView, SnapshotFrame};

/// 按差量下发 bounds / 缩放 / 可见性 / 页面几何；只在原生调用成功后推进已应用状态。
pub(crate) fn apply_layer_state(
    live: &dyn NativeWebView,
    applied: &mut AppliedState,
    frame: &SnapshotFrame,
    physical: (i32, i32, u32, u32),
    scale: f32,
) {
    let size_ok = physical.2 >= 2 && physical.3 >= 2;
    let desired_visible = frame.visible && size_ok;
    let (set_rect, set_visible) = applied.plan(physical, desired_visible);
    let set_scale = applied.plan_scale(scale);
    let mut mutated = false;
    let mut rect_ok = true;

    if set_rect || set_scale {
        match live.set_rect(frame.origin, frame.size, scale) {
            Ok(()) => {
                applied.commit_rect(physical);
                applied.commit_scale(scale);
                mutated = true;
            }
            Err(err) => {
                rect_ok = false;
                note_apply_failure(format!("set_rect failed: {err}"));
            }
        }
    }

    if set_visible {
        match live.set_visible(desired_visible) {
            Ok(()) => {
                applied.commit_visible(desired_visible);
                mutated = true;
            }
            Err(err) => note_apply_failure(format!("set_visible failed: {err}")),
        }
    }

    if applied.plan_page(frame.page) {
        match live.set_page_geometry(frame.page) {
            Ok(()) => {
                applied.commit_page(frame.page);
                mutated = true;
            }
            Err(err) => note_apply_failure(format!("set_page_geometry failed: {err}")),
        }
    }

    // 几何/可见性失败时仍允许提交旧画面，避免像素停在未提交状态。
    if mutated || !rect_ok || set_visible || set_scale {
        live.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::webview::{PageGeometry, SnapshotState};
    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeLog {
        rects: Vec<((f64, f64), (f64, f64), f32)>,
        visible: Vec<bool>,
        pages: Vec<Option<PageGeometry>>,
        commits: usize,
        fail_rect: bool,
    }

    struct FakeWebView {
        log: RefCell<FakeLog>,
    }

    impl NativeWebView for FakeWebView {
        fn set_rect(
            &self,
            origin: (f64, f64),
            size: (f64, f64),
            scale: f32,
        ) -> Result<(), String> {
            if self.log.borrow().fail_rect {
                return Err("boom".into());
            }
            self.log.borrow_mut().rects.push((origin, size, scale));
            Ok(())
        }

        fn set_page_geometry(&self, geometry: Option<PageGeometry>) -> Result<(), String> {
            self.log.borrow_mut().pages.push(geometry);
            Ok(())
        }

        fn set_visible(&self, visible: bool) -> Result<(), String> {
            self.log.borrow_mut().visible.push(visible);
            Ok(())
        }

        fn focus_parent(&self) -> Result<(), String> {
            Ok(())
        }

        fn focus_webview(&self) -> Result<(), String> {
            Ok(())
        }

        fn load(&self, _url: &str) -> Result<(), String> {
            Ok(())
        }

        fn eval(&self, _js: &str) -> Result<(), String> {
            Ok(())
        }

        fn commit(&self) {
            self.log.borrow_mut().commits += 1;
        }
    }

    fn frame(visible: bool, page: Option<PageGeometry>) -> SnapshotFrame {
        SnapshotFrame {
            mode_snapshot: true,
            visible,
            destroy: false,
            item_id: "item".into(),
            origin: (10.0, 20.0),
            size: (640.0, 480.0),
            scale: 1.0,
            page,
            ..Default::default()
        }
    }

    #[test]
    fn applies_each_field_once_and_commits() {
        let live = FakeWebView {
            log: RefCell::new(FakeLog::default()),
        };
        let mut applied = AppliedState::default();
        let page = Some(PageGeometry {
            full_w: 640.0,
            full_h: 900.0,
            hidden_top: 100.0,
            scale: 1.0,
        });
        apply_layer_state(&live, &mut applied, &frame(true, page), (10, 20, 640, 480), 1.0);
        {
            let log = live.log.borrow();
            assert_eq!(log.rects.len(), 1);
            assert_eq!(log.visible, vec![true]);
            assert_eq!(log.pages, vec![page]);
            assert_eq!(log.commits, 1);
        }
        // 相同状态不重复下发、不重复 commit。
        apply_layer_state(&live, &mut applied, &frame(true, page), (10, 20, 640, 480), 1.0);
        let log = live.log.borrow();
        assert_eq!(log.rects.len(), 1);
        assert_eq!(log.visible, vec![true]);
        assert_eq!(log.pages.len(), 1);
        assert_eq!(log.commits, 1);
    }

    #[test]
    fn offscreen_or_tiny_hides_surface() {
        let live = FakeWebView {
            log: RefCell::new(FakeLog::default()),
        };
        let mut applied = AppliedState::default();
        apply_layer_state(&live, &mut applied, &frame(false, None), (10, 20, 640, 480), 1.0);
        assert_eq!(live.log.borrow().visible, vec![false]);
        let mut applied = AppliedState::default();
        apply_layer_state(&live, &mut applied, &frame(true, None), (10, 20, 1, 1), 1.0);
        assert_eq!(live.log.borrow().visible, vec![false, false]);
    }

    #[test]
    fn failed_call_is_retried_next_frame_and_state_never_lies() {
        let live = FakeWebView {
            log: RefCell::new(FakeLog::default()),
        };
        live.log.borrow_mut().fail_rect = true;
        let mut applied = AppliedState::default();
        apply_layer_state(&live, &mut applied, &frame(true, None), (10, 20, 640, 480), 1.0);
        assert_eq!(applied.visible(), Some(true));
        assert_eq!(live.log.borrow().rects.len(), 0);
        live.log.borrow_mut().fail_rect = false;
        apply_layer_state(&live, &mut applied, &frame(true, None), (10, 20, 640, 480), 1.0);
        assert_eq!(live.log.borrow().rects.len(), 1);
    }

    #[test]
    fn dpi_scale_change_resends_bounds() {
        let live = FakeWebView {
            log: RefCell::new(FakeLog::default()),
        };
        let mut applied = AppliedState::default();
        apply_layer_state(&live, &mut applied, &frame(true, None), (10, 20, 640, 480), 1.0);
        apply_layer_state(&live, &mut applied, &frame(true, None), (15, 30, 960, 720), 1.5);
        let log = live.log.borrow();
        assert_eq!(log.rects.len(), 2);
        assert_eq!(log.rects[1].2, 1.5);
    }

    #[test]
    fn snapshot_host_create_failure_is_recorded_without_live() {
        let mut host = super::super::SnapshotHost::new();
        host.fail(0, "no runtime".into());
        assert_eq!(host.state(), SnapshotState::Failed("no runtime".into()));
    }
}
