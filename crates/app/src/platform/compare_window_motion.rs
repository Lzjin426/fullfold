//! Geometry and timing for the macOS drag preview and its handoff to the compare window.

#![cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewFrame {
    pub origin: (f32, f32),
    pub size: (f32, f32),
}

impl PreviewFrame {
    pub(super) fn anchored(pointer: (f32, f32), grab: (f32, f32), size: (f32, f32)) -> Self {
        Self {
            origin: (pointer.0 - grab.0 * size.0, pointer.1 - grab.1 * size.1),
            size,
        }
    }
}

const MARGIN: f32 = 12.;
pub(super) const EXPAND_MS: f32 = 180.;
pub(super) const RETURN_MS: f32 = 120.;
pub(super) const LAND_MS: f32 = 250.;

fn fit(size: (f32, f32), limit: (f32, f32)) -> f32 {
    (limit.0 / size.0).min(limit.1 / size.1)
}

pub(super) fn final_scale(size: (f32, f32), screen: PreviewFrame) -> f32 {
    let safe = (
        (screen.size.0 - 2. * MARGIN).max(1.),
        (screen.size.1 - 2. * MARGIN).max(1.),
    );
    fit(size, (screen.size.0 * 0.53, screen.size.1 * 0.86))
        .max(1.9)
        .min(fit(size, safe))
}

pub(super) fn floating_scale(size: (f32, f32), screen: PreviewFrame, rest: f32) -> f32 {
    let final_scale = final_scale(size, screen);
    if final_scale <= rest {
        return rest;
    }
    let nominal = (final_scale * 0.79).min(1.55);
    if nominal <= rest {
        return lerp(rest, final_scale, 0.5);
    }
    nominal
}

pub(super) fn landing_frame(
    pointer: (f32, f32),
    grab: (f32, f32),
    source_size: (f32, f32),
    screen: PreviewFrame,
) -> PreviewFrame {
    let scale = final_scale(source_size, screen);
    let size = (source_size.0 * scale, source_size.1 * scale);
    let (x, y) = PreviewFrame::anchored(pointer, grab, size).origin;
    let left = screen.origin.0 + MARGIN;
    let top = screen.origin.1 + MARGIN;
    let right = (screen.origin.0 + screen.size.0 - MARGIN - size.0).max(left);
    let bottom = (screen.origin.1 + screen.size.1 - MARGIN - size.1).max(top);
    PreviewFrame {
        origin: (x.clamp(left, right), y.clamp(top, bottom)),
        size,
    }
}

pub(super) fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

pub(super) fn lerp_frame(from: PreviewFrame, to: PreviewFrame, t: f32) -> PreviewFrame {
    PreviewFrame {
        origin: (
            lerp(from.origin.0, to.origin.0, t),
            lerp(from.origin.1, to.origin.1, t),
        ),
        size: (
            lerp(from.size.0, to.size.0, t),
            lerp(from.size.1, to.size.1, t),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{Curve, Tween};
    use std::time::Duration;
    use web_time::Instant;

    const SCREEN: PreviewFrame = PreviewFrame {
        origin: (0., 24.),
        size: (1440., 850.),
    };

    #[test]
    fn tight_portrait_keeps_both_growth_stages_and_fits_the_visible_screen() {
        let source = (220., 688.);
        let mid = floating_scale(source, SCREEN, 0.9);
        let end = final_scale(source, SCREEN);
        assert!(end > 1.19 && end < 1.21);
        assert!(0.9 < mid && mid < end);
        let grab = (0.23, 0.31);
        let pointer = (1412., 806.);
        let floating = PreviewFrame::anchored(pointer, grab, (source.0 * mid, source.1 * mid));
        let landed = landing_frame(pointer, grab, source, SCREEN);
        assert!((floating.origin.0 + grab.0 * floating.size.0 - pointer.0).abs() < 0.01);
        assert!((floating.origin.1 + grab.1 * floating.size.1 - pointer.1).abs() < 0.01);
        assert!(landed.origin.0 + landed.size.0 <= 1428.01);
        assert!(landed.origin.1 + landed.size.1 <= 862.01);
        assert!((landed.size.0 / landed.size.1 - source.0 / source.1).abs() < 0.001);
        eprintln!("tight portrait: floating={floating:?} landed={landed:?}");
    }

    #[test]
    fn landing_retains_the_asymmetric_grab_when_there_is_room() {
        let source = (200., 230.);
        let pointer = (700., 542.);
        let grab = (0.18, 0.63);
        let mid = floating_scale(source, SCREEN, 0.9);
        let from = PreviewFrame::anchored(pointer, grab, (source.0 * mid, source.1 * mid));
        let to = landing_frame(pointer, grab, source, SCREEN);
        for step in 0..=5 {
            let progress = Curve::CompareDrag.eval(step as f32 / 5.);
            let frame = lerp_frame(from, to, progress);
            assert!((frame.origin.0 + grab.0 * frame.size.0 - pointer.0).abs() < 0.01);
            assert!((frame.origin.1 + grab.1 * frame.size.1 - pointer.1).abs() < 0.01);
            eprintln!("landing {step}/5: {frame:?}");
        }
    }

    #[test]
    fn return_can_interrupt_expansion_and_landing_finishes_on_elapsed_time() {
        let start = Instant::now();
        let interrupt = start + Duration::from_millis(60);
        let mut scale = Tween::new(0.9);
        scale.retarget(1.55, EXPAND_MS, Curve::CompareDrag, start);
        let shown = scale.value(interrupt);
        assert!(0.9 < shown && shown < 1.55);
        scale.retarget(0.9, RETURN_MS, Curve::CompareDrag, interrupt);
        assert_eq!(scale.value(interrupt), shown);
        let back = interrupt + Duration::from_millis(120);
        assert!((scale.value(back) - 0.9).abs() < 0.001);
        scale.jump(0.);
        scale.retarget(1., LAND_MS, Curve::CompareDrag, back);
        assert!(!scale.done(back + Duration::from_millis(249)));
        assert!(scale.done(back + Duration::from_millis(250)));
    }

    #[test]
    fn already_large_detail_is_only_scaled_down_to_fit_at_landing() {
        let source = (1100., 1100.);
        assert_eq!(floating_scale(source, SCREEN, 1.), 1.);
        let target = landing_frame((700., 420.), (0.5, 0.5), source, SCREEN);
        assert!((target.size.1 - 826.).abs() < 0.01);
        assert!((target.size.0 - target.size.1).abs() < 0.01);
    }
}
