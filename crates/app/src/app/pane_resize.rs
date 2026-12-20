//! 分隔线只调整相邻栏。按实际显示宽度起拖，避免受窗口限制的栏在按下时跳动。
use crate::*;
use fullfold_core::config::typography::{INSPECTOR_WIDTH_MAX, INSPECTOR_WIDTH_MIN};

pub(super) const READER_MIN: f32 = 380.;
const GALLERY_MIN: f32 = 360.;

fn inspector_limit(viewport: f32, sidebar: f32, clips: bool, feed_min: f32) -> f32 {
    let content = if clips {
        READER_MIN + feed_min
    } else {
        GALLERY_MIN
    };
    (viewport - sidebar - content).clamp(INSPECTOR_WIDTH_MIN as f32, INSPECTOR_WIDTH_MAX as f32)
}

impl AppView {
    pub(super) fn feed_min_width(&self) -> f32 {
        if cfg!(target_os = "macos") && self.chrome.sidebar_collapsed {
            300.
        } else {
            CLIP_FEED_MIN_W
        }
    }

    // 视口变窄只影响当前呈现，不覆写用户上次手动设置的宽度。
    pub(super) fn inspector_limit(&self) -> f32 {
        let clips = self.space == AppSpace::Clips;
        let focus = clips && self.clip_focus_mode;
        let sidebar = if focus || self.chrome.sidebar_collapsed {
            0.
        } else {
            self.chrome.sidebar_w
        };
        inspector_limit(
            self.viewport_w,
            sidebar,
            clips,
            if focus { 0. } else { self.feed_min_width() },
        )
    }

    pub(super) fn begin_pane_resize(
        &mut self,
        kind: PaneDragKind,
        ev: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if ev.click_count == 2 {
            self.chrome.pane_drag = None;
            match kind {
                PaneDragKind::Sidebar => {
                    self.chrome.sidebar_w = SIDEBAR_W;
                    self.chrome.sidebar_spring.snap(SIDEBAR_W);
                }
                PaneDragKind::ClipFeed => self.chrome.clip_feed_w = CLIP_FEED_W,
                PaneDragKind::Inspector => self.set_inspector_width(INSPECTOR_W),
            }
            self.save_preferences();
        } else {
            let start_w = match kind {
                PaneDragKind::Sidebar => self.chrome.sidebar_spring.value,
                PaneDragKind::ClipFeed => self.collection.content_w,
                PaneDragKind::Inspector => self.chrome.inspector_spring.value,
            };
            self.chrome.pane_drag = Some(PaneDrag {
                kind,
                start_x: ev.position.x.as_f32(),
                start_w,
            });
        }
        cx.notify();
    }

    pub(super) fn set_inspector_width(&mut self, width: f32) {
        self.chrome.inspector_state.set_width(width);
        let visible = self
            .chrome
            .inspector_state
            .target_width()
            .min(self.inspector_limit());
        self.chrome.inspector_spring.snap(visible);
    }

    pub(super) fn move_pane_resize(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.chrome.pane_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_pane_resize(cx);
            return;
        }
        let dx = ev.position.x.as_f32() - drag.start_x;
        let available = self.viewport_w - self.chrome.inspector_spring.value.max(0.);
        match drag.kind {
            PaneDragKind::Sidebar => {
                let reserve = if self.space == AppSpace::Clips {
                    self.feed_min_width() + READER_MIN
                } else {
                    GALLERY_MIN
                };
                let max = (available - reserve).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W);
                let width = (drag.start_w + dx).clamp(SIDEBAR_MIN_W, max);
                self.chrome.sidebar_w = width;
                self.chrome.sidebar_spring.snap(width);
            }
            PaneDragKind::ClipFeed => {
                let min = self.feed_min_width();
                let max = (available - self.chrome.sidebar_spring.value - READER_MIN)
                    .clamp(min, CLIP_FEED_MAX_W);
                self.chrome.clip_feed_w = (drag.start_w + dx).clamp(min, max);
            }
            PaneDragKind::Inspector => {
                self.set_inspector_width((drag.start_w - dx).min(self.inspector_limit()));
            }
        }
        cx.notify();
    }

    pub(super) fn finish_pane_resize(&mut self, cx: &mut Context<Self>) -> bool {
        if self.chrome.pane_drag.take().is_none() {
            return false;
        }
        self.save_preferences();
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn inspector_reserves_room_for_visible_columns() {
        assert_eq!(
            inspector_limit(1360., 224., false, 240.),
            INSPECTOR_WIDTH_MAX as f32
        );
        assert_eq!(inspector_limit(1160., 224., true, 240.), 316.);
        assert_eq!(
            inspector_limit(1160., 0., true, 0.),
            INSPECTOR_WIDTH_MAX as f32
        );
        assert_eq!(
            inspector_limit(800., 300., true, 240.),
            INSPECTOR_WIDTH_MIN as f32
        );
    }
}
