//! Lifecycle and animation of the native single-image drag preview.

use super::PreviewFrame;
#[cfg(target_os = "macos")]
use super::{anchored_preview_origin, global_point, macos_impl, preview_motion};
#[cfg(target_os = "macos")]
use crate::motion::{Curve, Tween};
use gpui_kit::Window;

/// The same non-interactive panel follows the drag and covers the compare window's first frame.
#[derive(Default)]
pub(crate) struct DragPreview {
    #[cfg(target_os = "macos")]
    active: Option<ActivePreview>,
}

#[cfg(target_os = "macos")]
struct ActivePreview {
    panel: macos_impl::DragPanel,
    grab: (f32, f32),
    pointer: (f32, f32),
    source: (f32, f32),
    rest: f32,
    target: f32,
    scale: Tween,
    screen: Option<PreviewFrame>,
    hide_on_return: bool,
    align_return: Tween,
    return_origin: Option<(f32, f32)>,
    return_presented: Option<std::rc::Rc<()>>,
    landing: Option<(PreviewFrame, PreviewFrame)>,
}

impl DragPreview {
    pub(crate) fn start_anchored(
        &mut self,
        path: Option<&std::path::Path>,
        size: (f32, f32),
        radius: f32,
        grab: (f32, f32),
        point: (f32, f32),
        rest_scale: f32,
        fallback: Option<(&std::path::Path, gpui_kit::Hsla)>,
    ) -> bool {
        #[cfg(target_os = "macos")]
        {
            let Some(panel) = macos_impl::DragPanel::new(path, size, radius, fallback) else {
                return false;
            };
            panel.show_frame(PreviewFrame {
                origin: anchored_preview_origin(point, grab),
                size,
            });
            self.active = Some(ActivePreview {
                panel,
                grab: (grab.0 / size.0, grab.1 / size.1),
                pointer: point,
                source: (size.0 / rest_scale, size.1 / rest_scale),
                rest: rest_scale,
                target: rest_scale,
                scale: Tween::new(rest_scale),
                screen: None,
                hide_on_return: false,
                align_return: Tween::new(0.),
                return_origin: None,
                return_presented: None,
                landing: None,
            });
            true
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (path, size, radius, grab, point, rest_scale, fallback);
            false
        }
    }

    pub(crate) fn follow(
        &mut self,
        window: &Window,
        local: (f32, f32),
        outside: bool,
        detail: bool,
        reduced: bool,
    ) -> bool {
        #[cfg(target_os = "macos")]
        return self.active.is_some()
            && self.follow_at(
                global_point(window, local),
                outside,
                detail,
                reduced,
                web_time::Instant::now(),
            );
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (window, local, outside, detail, reduced);
            false
        }
    }

    #[cfg(target_os = "macos")]
    fn follow_at(
        &mut self,
        pointer: (f32, f32),
        outside: bool,
        detail: bool,
        reduced: bool,
        now: web_time::Instant,
    ) -> bool {
        if let Some(active) = &mut self.active {
            active.pointer = pointer;
            let returning = detail && !outside;
            if !returning {
                // Reentry into the drag uses the current scale but drops all alignment to the old canvas.
                active.return_origin = None;
                active.align_return.jump(0.);
                active.return_presented = None;
            } else if !active.hide_on_return {
                if reduced {
                    active.align_return.jump(1.);
                } else {
                    active.align_return.retarget(1., preview_motion::RETURN_MS, Curve::CompareDrag, now);
                }
            }
            active.hide_on_return = returning;
            let target = if outside && !reduced {
                let screen = active
                    .screen
                    .filter(|frame| {
                        pointer.0 >= frame.origin.0
                            && pointer.0 <= frame.origin.0 + frame.size.0
                            && pointer.1 >= frame.origin.1
                            && pointer.1 <= frame.origin.1 + frame.size.1
                    })
                    .or_else(|| macos_impl::visible_screen(pointer));
                active.screen = screen;
                screen.map_or(active.rest, |screen| {
                    preview_motion::floating_scale(active.source, screen, active.rest)
                })
            } else {
                active.rest
            };
            if reduced {
                active.scale.jump(active.rest);
            } else if (target - active.target).abs() > f32::EPSILON {
                let duration = if outside {
                    preview_motion::EXPAND_MS
                } else {
                    preview_motion::RETURN_MS
                };
                active
                    .scale
                    .retarget(target, duration, Curve::CompareDrag, now);
            }
            active.target = target;
            self.advance(now);
            return true;
        }
        false
    }

    pub(crate) fn advance(&mut self, now: web_time::Instant) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(active) = &self.active {
            let done = active.scale.done(now)
                && (active.landing.is_some() || active.align_return.done(now));
            let value = active.scale.value(now);
            let frame = if let Some((from, to)) = active.landing {
                preview_motion::lerp_frame(from, to, value)
            } else {
                let size = (active.source.0 * value, active.source.1 * value);
                let mut frame = PreviewFrame::anchored(active.pointer, active.grab, size);
                if let Some(origin) = active.return_origin {
                    let align = active.align_return.value(now);
                    frame.origin = (
                        preview_motion::lerp(frame.origin.0, origin.0, align),
                        preview_motion::lerp(frame.origin.1, origin.1, align),
                    );
                }
                frame
            };
            active.panel.show_frame(frame);
            return !done;
        }
        let _ = now;
        false
    }

    pub(crate) fn sync_return_origin(&mut self, window: &Window, local: (f32, f32)) {
        #[cfg(target_os = "macos")]
        if let Some(active) = &mut self.active
            && active.hide_on_return
        {
            active.return_origin = Some(global_point(window, local));
        }
        let _ = (window, local);
    }

    pub(crate) fn present_return(&mut self, now: web_time::Instant) -> Option<std::rc::Rc<()>> {
        #[cfg(target_os = "macos")]
        {
            let active = self.active.as_mut()?;
            if active.hide_on_return && active.scale.done(now) && active.align_return.done(now)
                && active.return_presented.is_none()
            {
                let ticket = std::rc::Rc::new(());
                active.return_presented = Some(ticket.clone());
                return Some(ticket);
            }
        }
        let _ = now;
        None
    }

    pub(crate) fn finish_return(&mut self, ticket: &std::rc::Rc<()>) {
        #[cfg(target_os = "macos")]
        if self.active.as_ref().and_then(|active| active.return_presented.as_ref())
            .is_some_and(|current| std::rc::Rc::ptr_eq(current, ticket))
        {
            self.active = None;
        }
        let _ = ticket;
    }

    pub(crate) fn is_visible(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.active.as_ref().is_some_and(|active| active.return_presented.is_none());
        #[cfg(not(target_os = "macos"))]
        false
    }

    pub(crate) fn begin_landing(&mut self, anchor: (f32, f32), reduced: bool) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(active) = &mut self.active
            && let Some(screen) = macos_impl::visible_screen(anchor)
        {
            let from = active.panel.frame();
            let to = preview_motion::landing_frame(anchor, active.grab, active.source, screen);
            active.hide_on_return = false;
            active.return_presented = None;
            active.landing = Some((from, to));
            active.scale.jump(if reduced { 1. } else { 0. });
            if !reduced {
                active.scale.retarget(
                    1.,
                    preview_motion::LAND_MS,
                    Curve::CompareDrag,
                    web_time::Instant::now(),
                );
            }
            return true;
        }
        let _ = (anchor, reduced);
        false
    }

    pub(crate) fn landing_ready(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.active.as_ref().is_some_and(|active| {
            active.landing.is_some() && active.scale.done(web_time::Instant::now())
        });
        #[cfg(not(target_os = "macos"))]
        false
    }

    pub(crate) fn landing_target(&self) -> Option<PreviewFrame> {
        #[cfg(target_os = "macos")]
        {
            let active = self.active.as_ref()?;
            active.landing.map(|_| active.panel.frame())
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    pub(crate) fn attach_arrival(&self, window: &Window) -> Option<std::path::PathBuf> {
        #[cfg(target_os = "macos")]
        if let Some(active) = &self.active {
            active.panel.attach_to(window);
            return active.panel.thumbnail().map(std::path::Path::to_path_buf);
        }
        let _ = window;
        None
    }

    pub(crate) fn apply_thumbnail(&mut self, source: &std::path::Path, path: &std::path::Path) {
        #[cfg(target_os = "macos")]
        if let Some(active) = &mut self.active {
            active.panel.apply_thumbnail(source, path);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (source, path);
    }
}
