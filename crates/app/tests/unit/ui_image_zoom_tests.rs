use super::*;

/// 快看版式：960×620 卡片，44px 头，2000×1000 原图。
fn lightbox_ctx() -> ZoomCtx {
    let (card_w, card_h, header): (f32, f32, f32) = (960.0, 620.0, 44.0);
    let body_h = card_h - header;
    let max_w = card_w - 24.0;
    let max_h = body_h - 24.0;
    ZoomCtx {
        fit: (max_w / 2000.0).min(max_h / 1000.0),
        img: (2000.0, 1000.0),
        viewport: (card_w, body_h),
        center: (480.0, 44.0 + body_h * 0.5),
    }
}

/// 详情版式：940×730 画布，1000×2000 竖图，画布中心在不同屏幕位置。
fn detail_ctx() -> ZoomCtx {
    let (canvas_w, canvas_h): (f32, f32) = (940.0, 730.0);
    let max_w = canvas_w - 112.0;
    let max_h = canvas_h - 72.0;
    ZoomCtx {
        fit: (max_w / 1000.0).min(max_h / 2000.0),
        img: (1000.0, 2000.0),
        viewport: (canvas_w, canvas_h),
        center: (224.0 + canvas_w * 0.5, 52.0 + canvas_h * 0.5),
    }
}

fn approx(a: (f32, f32), b: (f32, f32)) {
    assert!(
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01,
        "{a:?} != {b:?}"
    );
}

#[test]
fn pinch_zoom_increments_accumulate_for_both_surfaces() {
    for ctx in [lightbox_ctx(), detail_ctx()] {
        let mut view = ZoomView::new(1.0, false, (0.0, 0.0));
        view.pinch(&ctx, 0.25, ctx.center);
        approx((view.pan_x, view.pan_y), (0.0, 0.0));
        assert!((view.zoom - 1.25).abs() < 1e-4, "zoom={}", view.zoom);
        view.pinch(&ctx, 0.25, ctx.center);
        assert!((view.zoom - 1.5625).abs() < 1e-3, "zoom={}", view.zoom);
        // 捏合缩小回到基准以下同样生效。
        view.pinch(&ctx, -0.5, ctx.center);
        assert!((view.zoom - 0.78125).abs() < 1e-3, "zoom={}", view.zoom);
    }
}

#[test]
fn pinch_zoom_factor_is_finite_and_guarded() {
    assert_eq!(pinch_zoom_factor(0.0), 1.0);
    assert!((pinch_zoom_factor(0.1) - 1.1).abs() < 1e-6);
    assert_eq!(pinch_zoom_factor(f32::NAN), 1.0);
    assert_eq!(pinch_zoom_factor(-5.0), 0.05);
}

#[test]
fn zoom_about_keeps_pointer_anchored_content_fixed() {
    for ctx in [lightbox_ctx(), detail_ctx()] {
        let mut view = ZoomView::new(1.0, false, (0.0, 0.0));
        // 先放大到两轴都充分溢出，确保锚点解的平移量不会先被边界钳制。
        view.zoom_about(&ctx, 3.0, ctx.center);
        let pointer = (ctx.center.0 + 120.0, ctx.center.1 - 80.0);
        let before = {
            let offset = ctx.pointer_offset(pointer);
            let scale = ctx.scale(view);
            (
                (offset.0 - view.pan_x) / scale,
                (offset.1 - view.pan_y) / scale,
            )
        };
        view.zoom_about(&ctx, 1.2, pointer);
        let after = {
            let offset = ctx.pointer_offset(pointer);
            let scale = ctx.scale(view);
            (
                (offset.0 - view.pan_x) / scale,
                (offset.1 - view.pan_y) / scale,
            )
        };
        assert!(
            (before.0 - after.0).abs() < 0.5,
            "{before:?} vs {after:?}"
        );
        assert!(
            (before.1 - after.1).abs() < 0.5,
            "{before:?} vs {after:?}"
        );
        // 指针内容仍然停在原地：屏幕坐标不动。
        let offset = ctx.pointer_offset(pointer);
        let scale = ctx.scale(view);
        let screen = (
            view.pan_x + after.0 * scale,
            view.pan_y + after.1 * scale,
        );
        assert!((screen.0 - offset.0).abs() < 0.5 && (screen.1 - offset.1).abs() < 0.5);
    }
}

#[test]
fn zoom_is_clamped_to_min_and_max() {
    for ctx in [lightbox_ctx(), detail_ctx()] {
        let mut view = ZoomView::new(1.0, false, (0.0, 0.0));
        for _ in 0..80 {
            view.zoom_about(&ctx, 1.5, ctx.center);
        }
        assert_eq!(view.zoom, ZOOM_MAX);
        for _ in 0..160 {
            view.zoom_about(&ctx, 0.8, ctx.center);
        }
        assert_eq!(view.zoom, ZOOM_MIN);
    }
}

#[test]
fn scroll_zooms_when_fit_and_pans_when_overflowing() {
    for ctx in [lightbox_ctx(), detail_ctx()] {
        let mut view = ZoomView::new(1.0, false, (0.0, 0.0));
        assert!(!ctx.can_pan(view), "fit view must not pan");
        // 未放大：双指滑动 = 缩放，且以指针为中心、不留平移。
        view.scroll(&ctx, (0.0, 40.0), ctx.center, false);
        assert!((view.zoom - 1.08).abs() < 1e-4);
        approx((view.pan_x, view.pan_y), (0.0, 0.0));
        // 放大到溢出后：双指滑动 = 平移，倍率不变。
        view.zoom_about(&ctx, 2.5, ctx.center);
        assert!(ctx.can_pan(view));
        let zoom_before = view.zoom;
        let pan_before = (view.pan_x, view.pan_y);
        view.scroll(&ctx, (30.0, -20.0), ctx.center, false);
        assert_eq!(view.zoom, zoom_before);
        approx(
            (view.pan_x, view.pan_y),
            ctx.clamp_pan(view, (pan_before.0 + 30.0, pan_before.1 - 20.0)),
        );
        // Cmd/Ctrl + 滑动：始终缩放，不因溢出而变成平移。
        view.scroll(&ctx, (0.0, 40.0), ctx.center, true);
        assert!((view.zoom - zoom_before * 1.08).abs() < 1e-4);
    }
}

#[test]
fn pan_is_clamped_to_image_edges() {
    let ctx = detail_ctx();
    let mut view = ZoomView::new(1.0, false, (0.0, 0.0));
    view.zoom_about(&ctx, 2.0, ctx.center);
    let (w, h) = ctx.content(view);
    let limit = |content: f32, viewport: f32| ((content - viewport) * 0.5).max(0.0);
    view.pan_by(&ctx, (10_000.0, 10_000.0));
    approx(
        (view.pan_x, view.pan_y),
        (limit(w, ctx.viewport.0), limit(h, ctx.viewport.1)),
    );
    view.pan_by(&ctx, (-10_000.0, -10_000.0));
    approx(
        (view.pan_x, view.pan_y),
        (-limit(w, ctx.viewport.0), -limit(h, ctx.viewport.1)),
    );
    // 未溢出的轴始终居中。
    view.zoom_about(&ctx, 0.01, ctx.center);
    approx((view.pan_x, view.pan_y), (0.0, 0.0));
}

#[test]
fn pan_clamp_keeps_single_axis_overflow_centered_on_the_other_axis() {
    let ctx = lightbox_ctx(); // 2000×1000 宽图：放大 1.2× 后仅水平溢出
    let mut view = ZoomView::new(1.0, false, (0.0, 0.0));
    view.zoom_about(&ctx, 1.2, ctx.center);
    let (w, h) = ctx.content(view);
    assert!(w > ctx.viewport.0 && h <= ctx.viewport.1 + 0.5);
    view.pan_by(&ctx, (500.0, 500.0));
    approx((view.pan_x, view.pan_y), ((w - ctx.viewport.0) * 0.5, 0.0));
}

#[test]
fn wheel_factor_matches_existing_feel() {
    assert!((wheel_zoom_factor(40.0) - 1.08).abs() < 1e-6);
    assert!((wheel_zoom_factor(-40.0) - 0.92).abs() < 1e-6);
    assert_eq!(wheel_zoom_factor(f32::NAN), 1.0);
    assert_eq!(wheel_zoom_factor(-100_000.0), 0.05);
}

#[test]
fn double_click_toggles_between_fit_and_two_x() {
    let mut view = ZoomView::new(1.0, false, (120.0, -60.0));
    view.double_click();
    assert_eq!(view.zoom, DOUBLE_CLICK_ZOOM);
    approx((view.pan_x, view.pan_y), (0.0, 0.0));
    // 临界值内仍视为基准态；超过死区回到 1×。
    view.zoom = 1.1;
    view.double_click();
    assert_eq!(view.zoom, DOUBLE_CLICK_ZOOM);
    view.zoom = 1.5;
    view.double_click();
    assert_eq!(view.zoom, 1.0);
    assert!(!view.actual);
}

#[test]
fn reset_and_toggle_actual_return_to_baseline() {
    for ctx in [lightbox_ctx(), detail_ctx()] {
        let mut view = ZoomView::new(2.4, false, (33.0, 44.0));
        view.reset_fit();
        assert_eq!(view.zoom, 1.0);
        assert!(!view.actual);
        approx((view.pan_x, view.pan_y), (0.0, 0.0));

        view.toggle_actual();
        assert!(view.actual);
        view.zoom_step(&ctx, true);
        assert!(view.actual, "1:1 步进不改变模式");
        assert!((view.zoom - ZOOM_STEP_IN).abs() < 1e-4);
        view.toggle_actual();
        assert!(!view.actual);
        assert_eq!(view.zoom, 1.0);
        approx((view.pan_x, view.pan_y), (0.0, 0.0));
    }
}

#[test]
fn zoom_step_keeps_view_center_anchor() {
    let ctx = lightbox_ctx();
    let mut view = ZoomView::new(1.0, false, (0.0, 0.0));
    view.zoom_step(&ctx, true);
    assert!((view.zoom - ZOOM_STEP_IN).abs() < 1e-4);
    approx((view.pan_x, view.pan_y), (0.0, 0.0));
    // 步进沿用工具条既有手感：放大 ×1.1、缩小 ×0.9。
    view.zoom_step(&ctx, false);
    assert!((view.zoom - ZOOM_STEP_IN * ZOOM_STEP_OUT).abs() < 1e-4);
}
