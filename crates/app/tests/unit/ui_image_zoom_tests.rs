use super::*;
use crate::ui::image_viewer::wheel_zoom_factor;
use gpui_kit::{
    point, px, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase,
};
use std::time::Duration;
use web_time::Instant;

/// 快看灯箱版式：960×576 画布（100,80 起点），居中。
fn lightbox(img: (f32, f32)) -> ViewerViewport {
    ViewerViewport::new(ViewerRect::new(100.0, 80.0, 960.0, 576.0), Some(img))
}

fn desktop_env() -> ScrollEnv {
    ScrollEnv {
        is_linux: false,
        is_wasm: false,
    }
}

fn web_env() -> ScrollEnv {
    ScrollEnv {
        is_linux: false,
        is_wasm: true,
    }
}

fn line_event(dx_lines: f32, dy_lines: f32) -> ScrollEvent {
    ScrollEvent {
        position: point(px(580.0), px(368.0)),
        delta: ScrollDelta::Lines(point(dx_lines, dy_lines)),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    }
}

fn pixel_event(dx: f32, dy: f32, phase: TouchPhase, ctrl: bool) -> ScrollEvent {
    let mut modifiers = Modifiers::default();
    modifiers.control = ctrl;
    ScrollEvent {
        position: point(px(580.0), px(368.0)),
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        modifiers,
        touch_phase: phase,
        source: ScrollSource::Pointer,
    }
}

fn approx(a: f32, b: f32, eps: f32) {
    assert!((a - b).abs() <= eps, "{a} != {b} (eps {eps})");
}

// ---------- 1. 滚轮绝不叛变与回缩 ----------

fn rect_overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 && a.0 + a.2 > b.0 && a.1 < b.1 + b.3 && a.1 + a.3 > b.1
}

#[::core::prelude::v1::test]
fn quicklook_image_fit_reserves_tool_margins_and_stays_centered_on_window() {
    use crate::ui::overlay::{
        QUICKLOOK_IMAGE_CLOSE_INSET, QUICKLOOK_IMAGE_CLOSE_SIZE, QUICKLOOK_IMAGE_CTRL_BOTTOM,
        QUICKLOOK_IMAGE_CTRL_FALLBACK_W_MULTI, QUICKLOOK_IMAGE_CTRL_H, QUICKLOOK_IMAGE_FIT_PAD_X,
        QUICKLOOK_IMAGE_FIT_PAD_Y, QUICKLOOK_IMAGE_STEP_INSET, QUICKLOOK_IMAGE_STEP_SIZE,
    };
    let vp = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 1360.0, 860.0),
        Some((1800.0, 1200.0)),
    )
    .with_fit_inset(QUICKLOOK_IMAGE_FIT_PAD_X, QUICKLOOK_IMAGE_FIT_PAD_Y);
    approx(vp.fit_scale(), 740.0 / 1200.0, 1e-6);
    approx(vp.base_scale(), 740.0 / 1200.0, 1e-6);
    let rect = vp.image_rect(vp.base_scale(), (0.0, 0.0));
    approx(rect.x + rect.w * 0.5, 680.0, 0.01);
    approx(rect.y + rect.h * 0.5, 430.0, 0.01);
    assert!(rect.x >= QUICKLOOK_IMAGE_FIT_PAD_X - 0.01);
    assert!(rect.x + rect.w <= 1360.0 - QUICKLOOK_IMAGE_FIT_PAD_X + 0.01);
    assert!(rect.y >= QUICKLOOK_IMAGE_FIT_PAD_Y - 0.01);
    assert!(rect.y + rect.h <= 860.0 - QUICKLOOK_IMAGE_FIT_PAD_Y + 0.01);

    // 图片矩形必须避开左上 Live、右上关闭、左右切图与底部缩放胶囊。
    for (w, h) in [(1360.0, 860.0), (828.0, 640.0)] {
        let vp = ViewerViewport::new(ViewerRect::new(0.0, 0.0, w, h), Some((1800.0, 1200.0)))
            .with_fit_inset(QUICKLOOK_IMAGE_FIT_PAD_X, QUICKLOOK_IMAGE_FIT_PAD_Y);
        let r = vp.image_rect(vp.base_scale(), (0.0, 0.0));
        let image = (r.x, r.y, r.w, r.h);
        let controls = [
            (20.0, 20.0, 34.0, 34.0),
            (
                w - crate::ui::overlay::quicklook_close_right_inset()
                    - QUICKLOOK_IMAGE_CLOSE_SIZE,
                QUICKLOOK_IMAGE_CLOSE_INSET,
                QUICKLOOK_IMAGE_CLOSE_SIZE,
                QUICKLOOK_IMAGE_CLOSE_SIZE,
            ),
            (
                QUICKLOOK_IMAGE_STEP_INSET,
                (h - QUICKLOOK_IMAGE_STEP_SIZE) * 0.5,
                QUICKLOOK_IMAGE_STEP_SIZE,
                QUICKLOOK_IMAGE_STEP_SIZE,
            ),
            (
                w - QUICKLOOK_IMAGE_STEP_INSET - QUICKLOOK_IMAGE_STEP_SIZE,
                (h - QUICKLOOK_IMAGE_STEP_SIZE) * 0.5,
                QUICKLOOK_IMAGE_STEP_SIZE,
                QUICKLOOK_IMAGE_STEP_SIZE,
            ),
            (
                (w - QUICKLOOK_IMAGE_CTRL_FALLBACK_W_MULTI) * 0.5,
                h - QUICKLOOK_IMAGE_CTRL_BOTTOM - QUICKLOOK_IMAGE_CTRL_H,
                QUICKLOOK_IMAGE_CTRL_FALLBACK_W_MULTI,
                QUICKLOOK_IMAGE_CTRL_H,
            ),
        ];
        for control in controls {
            assert!(
                !rect_overlaps(image, control),
                "{w}x{h} 图片矩形 {image:?} 不得盖住控件 {control:?}"
            );
        }
    }

    // 极小窗口不会因边距大于视口产生非法倍率。
    let tiny = ViewerViewport::new(ViewerRect::new(0.0, 0.0, 20.0, 20.0), Some((100.0, 100.0)))
        .with_fit_inset(QUICKLOOK_IMAGE_FIT_PAD_X, QUICKLOOK_IMAGE_FIT_PAD_Y);
    assert!(tiny.base_scale().is_finite() && tiny.base_scale() > 0.0);
}

#[::core::prelude::v1::test]
fn detail_image_fit_clears_side_step_buttons() {
    use crate::ui::overlay::{DETAIL_IMAGE_FIT_PAD_X, DETAIL_IMAGE_FIT_PAD_Y};
    let vp = ViewerViewport::new(
        ViewerRect::new(260.0, 52.0, 900.0, 620.0),
        Some((1800.0, 1200.0)),
    )
    .with_fit_inset(DETAIL_IMAGE_FIT_PAD_X, DETAIL_IMAGE_FIT_PAD_Y);
    let r = vp.image_rect(vp.base_scale(), (0.0, 0.0));
    let image = (r.x, r.y, r.w, r.h);
    let prev = (260.0 + 12.0, 52.0 + (620.0 - 28.0) * 0.5, 28.0, 28.0);
    let next = (
        260.0 + 900.0 - 12.0 - 28.0,
        52.0 + (620.0 - 28.0) * 0.5,
        28.0,
        28.0,
    );
    assert!(!rect_overlaps(image, prev), "详情图片不得盖住左切图按钮");
    assert!(!rect_overlaps(image, next), "详情图片不得盖住右切图按钮");
}

#[::core::prelude::v1::test]
fn wheel_never_turns_into_pan_and_reverses_immediately() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let mut now = Instant::now();
    // 离中心的光标，放大后 pan 会移动；到达上限后继续上滚 pan 必须严格不变。
    let mut ev = line_event(0.0, 3.0);
    ev.position = point(px(640.0), px(300.0));
    let max = vp.max_scale();
    for _ in 0..80 {
        now += Duration::from_millis(20);
        state.handle_scroll(&vp, &ev, now, desktop_env(), true);
    }
    approx(state.scale, max, 1e-4);
    let pan_at_max = state.pan;
    for _ in 0..5 {
        now += Duration::from_millis(20);
        let outcome = state.handle_scroll(&vp, &ev, now, desktop_env(), true);
        assert_eq!(outcome, ScrollOutcome::Handled);
    }
    assert_eq!(state.pan, pan_at_max, "到上限继续上滚 pan 必须纹丝不动");
    approx(state.scale, max, 1e-4);

    // 立刻反滚一格：必须马上缩小，而不是继续平移。
    let down = line_event(0.0, -3.0);
    now += Duration::from_millis(20);
    state.handle_scroll(&vp, &down, now, desktop_env(), true);
    assert!(state.scale < max - 1e-4, "反滚必须立刻缩小");
}

#[::core::prelude::v1::test]
fn single_axis_overflow_vertical_wheel_still_zooms() {
    // 2000×600 宽图：放大后仅水平溢出，垂直轴不溢出。
    let vp = lightbox((2000.0, 600.0));
    let mut state = ImageViewerState::new();
    let center = vp.center();
    state.zoom_to_about(&vp, 0.7, center);
    assert!(vp.can_pan(state.scale), "水平溢出应可平移");
    let (_, h) = vp.content_size(state.scale);
    assert!(h <= vp.rect.h + 0.5, "垂直轴未溢出");
    let before = state.scale;
    let now = Instant::now();
    state.handle_scroll(&vp, &line_event(0.0, 3.0), now, desktop_env(), true);
    assert!(state.scale > before + 1e-4, "宽图单轴溢出时竖滚仍须缩放（无死轮）");
    approx(state.pan.1, 0.0, 0.01);
    // Shift+滚轮被系统投到 delta.x：不误响应、不意外平移。
    let scale_before = state.scale;
    let pan_before = state.pan;
    state.handle_scroll(&vp, &line_event(3.0, 0.0), now, desktop_env(), true);
    assert_eq!(state.scale, scale_before);
    assert_eq!(state.pan, pan_before);
}

// ---------- 2. 指数对称性与锚点精度 ----------

#[::core::prelude::v1::test]
fn exponential_wheel_is_symmetric_and_guards_extremes() {
    let up = wheel_zoom_factor(120.0);
    let down = wheel_zoom_factor(-120.0);
    approx(up * down, 1.0, 1e-5);
    let extreme = wheel_zoom_factor(-100_000.0);
    assert!(extreme.is_finite() && extreme > 0.0, "极端负脉冲不得 NaN/反转");
    assert_eq!(wheel_zoom_factor(f32::NAN), 1.0);
    assert_eq!(wheel_zoom_factor_with_rate(40.0, f32::NAN), 1.0);
}

#[::core::prelude::v1::test]
fn zoom_about_keeps_pointer_texture_fixed_and_reverses_symmetrically() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let center = vp.center();
    state.zoom_to_about(&vp, 1.0, center);
    let pointer = (center.0 + 180.0, center.1 - 90.0);
    let offset = vp.pointer_offset(pointer);
    let uv_before = (
        (offset.0 - state.pan.0) / state.scale,
        (offset.1 - state.pan.1) / state.scale,
    );
    for _ in 0..10 {
        state.zoom_wheel_px(&vp, 8.0, pointer, WHEEL_RATE);
    }
    for _ in 0..10 {
        state.zoom_wheel_px(&vp, -8.0, pointer, WHEEL_RATE);
    }
    approx(state.scale, 1.0, 1e-4);
    let uv_after = (
        (offset.0 - state.pan.0) / state.scale,
        (offset.1 - state.pan.1) / state.scale,
    );
    let drift_x = (uv_after.0 - uv_before.0).abs() * state.scale;
    let drift_y = (uv_after.1 - uv_before.1).abs() * state.scale;
    assert!(drift_x < 0.5 && drift_y < 0.5, "锚点漂移 {drift_x}px / {drift_y}px");

    // 极端负脉冲安全下钳到适应基准，不 NaN、不反转。
    state.zoom_wheel_px(&vp, -10_000.0, pointer, WHEEL_RATE);
    assert!(state.scale.is_finite());
    approx(state.scale, vp.base_scale(), 1e-5);
    approx(state.pan.0, 0.0, 0.01);
    approx(state.pan.1, 0.0, 0.01);
}

// ---------- 3. 高分辨率与小图边界 / 智能双击 ----------

#[::core::prelude::v1::test]
fn high_resolution_can_exceed_actual_and_shrink_back_to_fit() {
    let vp = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 900.0, 576.0),
        Some((4000.0, 3000.0)),
    );
    assert!(vp.base_scale() < 0.2);
    assert!(vp.max_scale() >= 8.0);
    let mut state = ImageViewerState::new();
    let now = Instant::now();
    for _ in 0..40 {
        state.handle_scroll(&vp, &line_event(0.0, 3.0), now, desktop_env(), true);
        if state.scale >= 1.0 {
            break;
        }
    }
    assert!(state.scale >= 1.0 - 1e-4, "4K 图必须能放大到 1:1 以上，scale={}", state.scale);
    // 切 1:1 后可顺滑缩回适应窗口。
    state.set_actual(&vp);
    approx(state.scale, 1.0, 1e-4);
    for _ in 0..80 {
        state.handle_scroll(&vp, &line_event(0.0, -3.0), now, desktop_env(), true);
    }
    approx(state.scale, vp.base_scale(), 1e-5);
    assert!(state.is_fit(&vp));
}

#[::core::prelude::v1::test]
fn small_icon_defaults_to_one_to_one_and_double_click_smart_zoom() {
    let vp = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 900.0, 576.0),
        Some((120.0, 120.0)),
    );
    assert!(vp.fit_scale() > 1.0);
    approx(vp.base_scale(), 1.0, 1e-5);
    let mut state = ImageViewerState::new();
    state.sync_viewport(&vp);
    approx(state.scale, 1.0, 1e-5);
    assert_eq!(vp.content_size(state.scale), (120.0, 120.0));
    let center = vp.center();
    state.double_click(&vp, (center.0 + 30.0, center.1 + 20.0));
    approx(state.scale, 2.0, 1e-4);
    state.double_click(&vp, center);
    approx(state.scale, 1.0, 1e-4);
    approx(state.pan.0, 0.0, 0.01);
    approx(state.pan.1, 0.0, 0.01);
}

#[::core::prelude::v1::test]
fn double_click_large_image_zooms_to_actual_anchored_and_resets() {
    let vp = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 900.0, 576.0),
        Some((4000.0, 3000.0)),
    );
    let mut state = ImageViewerState::new();
    state.sync_viewport(&vp);
    let center = vp.center();
    let pointer = (center.0 + 120.0, center.1 - 80.0);
    let offset = vp.pointer_offset(pointer);
    let uv = (
        (offset.0 - state.pan.0) / state.scale,
        (offset.1 - state.pan.1) / state.scale,
    );
    state.double_click(&vp, pointer);
    approx(state.scale, 1.0, 1e-4);
    let screen_x = center.0 + state.pan.0 + uv.0 * state.scale;
    let screen_y = center.1 + state.pan.1 + uv.1 * state.scale;
    assert!((screen_x - pointer.0).abs() < 0.5 && (screen_y - pointer.1).abs() < 0.5);
    // 放大态再次双击：一键复位适应并居中。
    state.double_click(&vp, pointer);
    approx(state.scale, vp.base_scale(), 1e-5);
    approx(state.pan.0, 0.0, 0.01);
    approx(state.pan.1, 0.0, 0.01);
}

// ---------- 4. 触控板手势与防惯性穿透 ----------

#[::core::prelude::v1::test]
fn pinch_factors_cover_mac_linux_and_extremes() {
    approx(pinch_zoom_factor(0.1, false), 1.1, 1e-6);
    assert_eq!(pinch_zoom_factor(f32::NAN, false), 1.0);
    approx(pinch_zoom_factor(-5.0, false), 0.2, 1e-6);
    // Linux 线性差温和钳制在 ±0.4。
    approx(pinch_zoom_factor(5.0, true), 1.4, 1e-6);
    approx(pinch_zoom_factor(-5.0, true), 0.6, 1e-6);
}

#[::core::prelude::v1::test]
fn pinch_zooms_anchored_about_pointer() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let center = vp.center();
    state.zoom_to_about(&vp, 1.0, center);
    let pointer = (center.0 + 120.0, center.1 - 70.0);
    let offset = vp.pointer_offset(pointer);
    let uv_before = (
        (offset.0 - state.pan.0) / state.scale,
        (offset.1 - state.pan.1) / state.scale,
    );
    state.pinch(&vp, 0.25, pointer, false);
    let uv_after = (
        (offset.0 - state.pan.0) / state.scale,
        (offset.1 - state.pan.1) / state.scale,
    );
    assert!((uv_after.0 - uv_before.0).abs() < 0.5);
    assert!((uv_after.1 - uv_before.1).abs() < 0.5);
    approx(state.scale, 1.25, 1e-4);
}

#[::core::prelude::v1::test]
fn trackpad_zoomed_pans_smoothly_and_clamps_without_swiping() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let center = vp.center();
    state.zoom_to_about(&vp, 1.0, center);
    let t0 = Instant::now();
    let env = desktop_env();
    assert_eq!(
        state.handle_scroll(
            &vp,
            &pixel_event(0.0, 0.0, TouchPhase::Started, false),
            t0,
            env,
            true
        ),
        ScrollOutcome::Handled
    );
    state.handle_scroll(
        &vp,
        &pixel_event(30.0, -20.0, TouchPhase::Moved, false),
        t0 + Duration::from_millis(8),
        env,
        true,
    );
    approx(state.pan.0, 30.0, 0.01);
    approx(state.pan.1, -20.0, 0.01);
    state.handle_scroll(
        &vp,
        &pixel_event(-10.0, 5.0, TouchPhase::Moved, false),
        t0 + Duration::from_millis(16),
        env,
        true,
    );
    approx(state.pan.0, 20.0, 0.01);
    approx(state.pan.1, -15.0, 0.01);
    // 顶到左右边缘：钳制稳住，绝不穿透切图。
    let outcome = state.handle_scroll(
        &vp,
        &pixel_event(100_000.0, 100_000.0, TouchPhase::Moved, false),
        t0 + Duration::from_millis(24),
        env,
        true,
    );
    assert_eq!(outcome, ScrollOutcome::Handled);
    let (limit_x, limit_y) = vp.clamp_pan(state.scale, (100_000.0, 100_000.0));
    approx(state.pan.0, limit_x, 0.01);
    approx(state.pan.1, limit_y, 0.01);
    let outcome = state.handle_scroll(
        &vp,
        &pixel_event(-100_000.0, 0.0, TouchPhase::Moved, false),
        t0 + Duration::from_millis(32),
        env,
        true,
    );
    assert_eq!(outcome, ScrollOutcome::Handled);
    approx(state.pan.0, -limit_x, 0.01);
}

#[::core::prelude::v1::test]
fn trackpad_fit_ignores_vertical_and_swipes_once_with_inertia_lock() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = desktop_env();
    let t0 = Instant::now();
    // 未放大：竖向双指滑动完全忽略，不误放大。
    state.handle_scroll(&vp, &pixel_event(0.0, 0.0, TouchPhase::Started, false), t0, env, true);
    for k in 1..=5 {
        state.handle_scroll(
            &vp,
            &pixel_event(0.0, 100.0, TouchPhase::Moved, false),
            t0 + Duration::from_millis(k * 8),
            env,
            true,
        );
    }
    approx(state.scale, vp.base_scale(), 1e-5);
    approx(state.pan.0, 0.0, 0.01);
    approx(state.pan.1, 0.0, 0.01);

    // 水平轻扫达到阈值：单次触发切下一张。
    let mut t = t0 + Duration::from_millis(60);
    state.handle_scroll(&vp, &pixel_event(0.0, 0.0, TouchPhase::Started, false), t, env, true);
    let mut navigated = 0;
    for _ in 0..4 {
        t += Duration::from_millis(8);
        if let ScrollOutcome::Navigate(delta) = state.handle_scroll(
            &vp,
            &pixel_event(20.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        ) {
            assert_eq!(delta, 1);
            navigated += 1;
        }
    }
    assert_eq!(navigated, 1, "同手势只触发一次切图");

    // 同手势剩余帧 + Ended 后 30 帧惯性 Moved 全部被吞掉，绝不连切第 2 张。
    for _ in 0..10 {
        t += Duration::from_millis(8);
        let outcome = state.handle_scroll(
            &vp,
            &pixel_event(120.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        );
        assert_eq!(outcome, ScrollOutcome::Handled);
    }
    t += Duration::from_millis(8);
    state.handle_scroll(&vp, &pixel_event(0.0, 0.0, TouchPhase::Ended, false), t, env, true);
    for _ in 0..30 {
        t += Duration::from_millis(8);
        let outcome = state.handle_scroll(
            &vp,
            &pixel_event(100.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        );
        assert_eq!(outcome, ScrollOutcome::Handled, "惯性尾流不得连切");
    }

    // 新 Started 解锁，可再次切图。
    t += Duration::from_millis(400);
    state.handle_scroll(&vp, &pixel_event(0.0, 0.0, TouchPhase::Started, false), t, env, true);
    let mut nav2 = 0;
    for _ in 0..4 {
        t += Duration::from_millis(8);
        if let ScrollOutcome::Navigate(_) = state.handle_scroll(
            &vp,
            &pixel_event(20.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        ) {
            nav2 += 1;
        }
    }
    assert_eq!(nav2, 1);
}

#[::core::prelude::v1::test]
fn swipe_latch_unlocks_after_silence_timeout() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = desktop_env();
    let mut t = Instant::now();
    state.handle_scroll(&vp, &pixel_event(0.0, 0.0, TouchPhase::Started, false), t, env, true);
    let mut nav = 0;
    for _ in 0..4 {
        t += Duration::from_millis(8);
        if state.handle_scroll(&vp, &pixel_event(20.0, 0.0, TouchPhase::Moved, false), t, env, true)
            == ScrollOutcome::Navigate(1)
        {
            nav += 1;
        }
    }
    assert_eq!(nav, 1);
    // 静默 300ms（未超过触控板会话 500ms 超时）后再次横滑可重新触发。
    t += Duration::from_millis(300);
    let outcome = state.handle_scroll(&vp, &pixel_event(80.0, 0.0, TouchPhase::Moved, false), t, env, true);
    assert_eq!(outcome, ScrollOutcome::Navigate(1));
}

#[::core::prelude::v1::test]
fn single_image_lightbox_swallow_swipe() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = desktop_env();
    let t0 = Instant::now();
    state.handle_scroll(&vp, &pixel_event(0.0, 0.0, TouchPhase::Started, false), t0, env, false);
    let outcome = state.handle_scroll(
        &vp,
        &pixel_event(100.0, 0.0, TouchPhase::Moved, false),
        t0 + Duration::from_millis(8),
        env,
        false,
    );
    assert_eq!(outcome, ScrollOutcome::Handled, "单图灯箱直接忽略横滑切图");
}

#[::core::prelude::v1::test]
fn windows_pinch_leading_scroll_frames_do_not_swipe_or_jump() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = desktop_env();
    let t0 = Instant::now();
    let mut t = t0;
    for _ in 0..2 {
        t += Duration::from_millis(8);
        let outcome = state.handle_scroll(
            &vp,
            &pixel_event(0.0, 1.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        );
        assert_eq!(outcome, ScrollOutcome::Handled);
    }
    approx(state.pan.0, 0.0, 0.01);
    approx(state.pan.1, 0.0, 0.01);
    let before = state.scale;
    state.pinch(&vp, 0.1, vp.center(), false);
    assert!(state.scale > before);
    approx(state.pan.0, 0.0, 0.01);
    approx(state.pan.1, 0.0, 0.01);
}

// ---------- 5. macOS 平滑鼠标识别 ----------

#[::core::prelude::v1::test]
fn macos_smooth_mouse_pixels_always_zoom_never_pan() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = desktop_env();
    let mut t = Instant::now();
    for _ in 0..5 {
        t += Duration::from_millis(16);
        // Mos / LinearMouse：Pixels 流但从未收到 TouchPhase::Started。
        let outcome = state.handle_scroll(&vp, &pixel_event(0.0, 40.0, TouchPhase::Moved, false), t, env, true);
        assert_eq!(outcome, ScrollOutcome::Handled);
    }
    let zoomed = state.scale;
    assert!(zoomed > vp.base_scale() + 1e-4, "平滑鼠标应稳定走缩放");
    approx(state.pan.0, 0.0, 0.01);
    approx(state.pan.1, 0.0, 0.01);
    // 已放大（可平移）后仍继续缩放，绝不叛变平移。
    state.zoom_to_about(&vp, 2.0, vp.center());
    let before = state.scale;
    t += Duration::from_millis(16);
    state.handle_scroll(&vp, &pixel_event(0.0, 40.0, TouchPhase::Moved, false), t, env, true);
    assert!(state.scale > before);
    approx(state.pan.0, 0.0, 0.01);
    // 反滚立刻缩小。
    t += Duration::from_millis(16);
    let mid = state.scale;
    state.handle_scroll(&vp, &pixel_event(0.0, -40.0, TouchPhase::Moved, false), t, env, true);
    assert!(state.scale < mid);
}

// ---------- 6. Web 启发式分类 ----------

#[::core::prelude::v1::test]
fn web_heuristic_classifies_mouse_and_trackpad() {
    assert_eq!(classify_web_pixels(0.0, 100.0, None), WebScrollKind::Mouse);
    assert_eq!(classify_web_pixels(0.0, -120.0, Some(20.0)), WebScrollKind::Mouse);
    assert_eq!(classify_web_pixels(4.0, 2.0, Some(16.0)), WebScrollKind::Trackpad);
    assert_eq!(classify_web_pixels(0.0, 10.0, Some(16.0)), WebScrollKind::Trackpad);
    assert_eq!(classify_web_pixels(0.0, 10.0, Some(100.0)), WebScrollKind::Trackpad);
}

#[::core::prelude::v1::test]
fn web_web_session_lock_and_ctrl_pinch_rate() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = web_env();
    let t0 = Instant::now();
    // 第一帧纯 Y 大步长 = 鼠标滚轮。
    state.handle_scroll(&vp, &pixel_event(0.0, 100.0, TouchPhase::Moved, false), t0, env, true);
    let s1 = state.scale;
    assert!(s1 > vp.base_scale() + 1e-4);
    // 250ms 会话锁内即便出现 X 分量，仍沿用鼠标缩放，不抖成触控板。
    state.handle_scroll(
        &vp,
        &pixel_event(5.0, 20.0, TouchPhase::Moved, false),
        t0 + Duration::from_millis(80),
        env,
        true,
    );
    assert!(state.scale > s1 + 1e-4, "会话锁内应继续缩放");
    // 锁定过期后重新分类：小脉冲带 X 分量 = 触控板，未放大竖滑忽略。
    let s2 = state.scale;
    state.handle_scroll(
        &vp,
        &pixel_event(5.0, 20.0, TouchPhase::Moved, false),
        t0 + Duration::from_millis(400),
        env,
        true,
    );
    approx(state.scale, s2, 1e-6);

    // ctrlKey 捏合单独校准灵敏度。
    let mut pinch_state = ImageViewerState::new();
    pinch_state.sync_viewport(&vp);
    let base = pinch_state.scale;
    pinch_state.handle_scroll(
        &vp,
        &pixel_event(0.0, 5.0, TouchPhase::Moved, true),
        t0,
        env,
        true,
    );
    approx(
        pinch_state.scale / base,
        (WEB_CTRL_ZOOM_RATE * 5.0).exp(),
        1e-4,
    );
}

#[::core::prelude::v1::test]
fn web_trackpad_pans_when_zoomed() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    state.zoom_to_about(&vp, 1.0, vp.center());
    let env = web_env();
    let t0 = Instant::now();
    state.handle_scroll(&vp, &pixel_event(10.0, 20.0, TouchPhase::Moved, false), t0, env, true);
    approx(state.pan.0, 10.0, 0.01);
    approx(state.pan.1, 20.0, 0.01);
}

// ---------- 7. 拖拽不粘手与生命周期 ----------

#[::core::prelude::v1::test]
fn drag_keeps_panning_outside_and_self_heals_when_button_released() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let center = vp.center();
    // 未放大不可拖拽。
    assert!(!state.drag_start(&vp, center));
    state.zoom_to_about(&vp, 1.0, center);
    assert!(state.drag_start(&vp, center));
    // 微小抖动不置 dragged。
    assert!(state.drag_move(&vp, (center.0 + 1.0, center.1 + 1.0), true));
    assert!(!state.dragged, "位移未超过阈值不应置 dragged");
    // 移动到画布外仍持续平移。
    let outside = (vp.rect.x - 500.0, vp.rect.y - 500.0);
    assert!(state.drag_move(&vp, outside, true));
    assert!(state.dragged);
    let pan_before = state.pan;
    // 收到 Button::Left 已松开：立即自愈取消拖拽。
    assert!(state.drag_move(&vp, outside, false));
    assert!(state.drag.is_none(), "自愈后不得残留拖拽状态");
    // 后续移动不再平移。
    assert!(!state.drag_move(&vp, (outside.0 + 50.0, outside.1 + 50.0), true));
    assert_eq!(state.pan, pan_before);
    // 生命周期清理清空拖拽与手势。
    state.drag_start(&vp, center);
    state.cancel_interaction();
    assert!(state.drag.is_none());
    assert!(!state.dragged);
}

#[::core::prelude::v1::test]
fn reset_clears_zoom_pan_and_drag_for_next_image() {
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    state.zoom_to_about(&vp, 2.0, vp.center());
    state.drag_start(&vp, vp.center());
    state.reset_all();
    assert_eq!(state.scale, 0.0);
    assert_eq!(state.pan, (0.0, 0.0));
    assert!(state.drag.is_none());
    assert_eq!(state.mode, ViewerZoomMode::Fit);
    state.sync_viewport(&vp);
    approx(state.scale, vp.base_scale(), 1e-5);
}

#[::core::prelude::v1::test]
fn preview_step_reset_for_step_keeps_gesture_lock_desktop() {
    // 回归：横滑触发 Navigate -> preview_step 调用 reset_for_step 后，同手势后续帧与
    // 惯性 Moved 绝不能二次切图，也绝不能因平滑鼠标分支把新图误缩放/平移。
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = desktop_env();
    let mut t = Instant::now();
    state.handle_scroll(
        &vp,
        &pixel_event(0.0, 0.0, TouchPhase::Started, false),
        t,
        env,
        true,
    );
    let mut navigated = 0;
    for _ in 0..4 {
        t += Duration::from_millis(8);
        if state.handle_scroll(
            &vp,
            &pixel_event(20.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        ) == ScrollOutcome::Navigate(1)
        {
            navigated += 1;
        }
    }
    assert_eq!(navigated, 1);
    // 模拟 preview_step 切到新图：清缩放/平移/拖拽，但保留手势会话与单手势锁。
    state.zoom_to_about(&vp, 2.0, vp.center());
    state.drag_start(&vp, vp.center());
    state.reset_for_step();
    assert_eq!(state.scale, 0.0);
    assert_eq!(state.pan, (0.0, 0.0));
    assert!(state.drag.is_none());
    assert!(!state.dragged);
    for _ in 0..30 {
        t += Duration::from_millis(8);
        let outcome = state.handle_scroll(
            &vp,
            &pixel_event(100.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        );
        assert_eq!(outcome, ScrollOutcome::Handled, "reset_for_step 后惯性帧不得再次切图");
        approx(state.scale, vp.base_scale(), 1e-5);
        approx(state.pan.0, 0.0, 0.01);
        approx(state.pan.1, 0.0, 0.01);
    }
    // 同一会话静默 >220ms 后解锁 swipe 锁（未收到 Ended，触控板会话仍在）。
    t += Duration::from_millis(260);
    let outcome = state.handle_scroll(
        &vp,
        &pixel_event(80.0, 0.0, TouchPhase::Moved, false),
        t,
        env,
        true,
    );
    assert_eq!(outcome, ScrollOutcome::Navigate(1));
}

#[::core::prelude::v1::test]
fn preview_step_reset_for_step_keeps_inertia_tail_until_new_started_desktop() {
    // 回归：Ended 后的惯性尾流在 reset_for_step 后仍被吞掉，直到新 Started 才解锁。
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = desktop_env();
    let mut t = Instant::now();
    state.handle_scroll(
        &vp,
        &pixel_event(0.0, 0.0, TouchPhase::Started, false),
        t,
        env,
        true,
    );
    let mut navigated = 0;
    for _ in 0..4 {
        t += Duration::from_millis(8);
        if state.handle_scroll(
            &vp,
            &pixel_event(20.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        ) == ScrollOutcome::Navigate(1)
        {
            navigated += 1;
        }
    }
    assert_eq!(navigated, 1);
    state.reset_for_step();
    t += Duration::from_millis(8);
    state.handle_scroll(
        &vp,
        &pixel_event(0.0, 0.0, TouchPhase::Ended, false),
        t,
        env,
        true,
    );
    for _ in 0..30 {
        t += Duration::from_millis(8);
        let outcome = state.handle_scroll(
            &vp,
            &pixel_event(100.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        );
        assert_eq!(outcome, ScrollOutcome::Handled, "惯性尾流不得穿透切图");
        approx(state.scale, vp.base_scale(), 1e-5);
        approx(state.pan.0, 0.0, 0.01);
        approx(state.pan.1, 0.0, 0.01);
    }
    // 新 Started 解锁新一次性手势。
    t += Duration::from_millis(8);
    state.handle_scroll(
        &vp,
        &pixel_event(0.0, 0.0, TouchPhase::Started, false),
        t,
        env,
        true,
    );
    let mut unlocked = 0;
    for _ in 0..4 {
        t += Duration::from_millis(8);
        if state.handle_scroll(
            &vp,
            &pixel_event(20.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        ) == ScrollOutcome::Navigate(1)
        {
            unlocked += 1;
        }
    }
    assert_eq!(unlocked, 1);
}

#[::core::prelude::v1::test]
fn preview_step_reset_for_step_keeps_lock_web() {
    // 回归：Web 端 reset_for_step 后惯性帧不得重新累计 72px 连切，也不得缩放/平移新图。
    let vp = lightbox((2000.0, 1000.0));
    let mut state = ImageViewerState::new();
    let env = web_env();
    let mut t = Instant::now();
    let mut navigated = 0;
    for _ in 0..4 {
        t += Duration::from_millis(8);
        if state.handle_scroll(
            &vp,
            &pixel_event(20.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        ) == ScrollOutcome::Navigate(1)
        {
            navigated += 1;
        }
    }
    assert_eq!(navigated, 1);
    state.zoom_to_about(&vp, 2.0, vp.center());
    state.reset_for_step();
    for _ in 0..30 {
        t += Duration::from_millis(8);
        let outcome = state.handle_scroll(
            &vp,
            &pixel_event(20.0, 0.0, TouchPhase::Moved, false),
            t,
            env,
            true,
        );
        assert_eq!(outcome, ScrollOutcome::Handled, "Web 单手势惯性不得二次 Navigate");
        approx(state.scale, vp.base_scale(), 1e-5);
        approx(state.pan.0, 0.0, 0.01);
        approx(state.pan.1, 0.0, 0.01);
    }
    // 静默超过 Web 会话锁 250ms 且超过惯性冷却 220ms 后解锁。
    t += Duration::from_millis(300);
    let outcome = state.handle_scroll(
        &vp,
        &pixel_event(80.0, 0.0, TouchPhase::Moved, false),
        t,
        env,
        true,
    );
    assert_eq!(outcome, ScrollOutcome::Navigate(1));
}

// ---------- 8. 视口变化重钳制 ----------

#[::core::prelude::v1::test]
fn viewport_resize_reclamps_pan_and_tracks_fit_mode() {
    let small = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 640.0, 400.0),
        Some((2000.0, 1000.0)),
    );
    let mut state = ImageViewerState::new();
    state.zoom_to_about(&small, 2.0, small.center());
    state.pan_by(&small, (100_000.0, 100_000.0));
    let (old_x, old_y) = state.pan;
    let larger = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 1200.0, 1000.0),
        Some((2000.0, 1000.0)),
    );
    state.sync_viewport(&larger);
    let expected = larger.clamp_pan(state.scale, (old_x, old_y));
    approx(state.pan.0, expected.0, 0.01);
    approx(state.pan.1, expected.1, 0.01);
    assert!(state.pan.0 < old_x || state.pan.1 < old_y, "视口变化必须重钳制");

    // 适应态随视口变化保持完整适应并居中。
    let mut fit_state = ImageViewerState::new();
    fit_state.sync_viewport(&small);
    approx(fit_state.scale, small.base_scale(), 1e-5);
    fit_state.sync_viewport(&larger);
    approx(fit_state.scale, larger.base_scale(), 1e-5);
    assert_eq!(fit_state.pan, (0.0, 0.0));
}

// ---------- 9. 胶片条节流 ----------

#[::core::prelude::v1::test]
fn filmstrip_scroll_throttles_trackpad_frames_and_keeps_wheel_steps() {
    use crate::ui::detail_view::{filmstrip_scroll_step, FilmstripScrollState};
    let mut strip = FilmstripScrollState::default();
    let t0 = Instant::now();
    let mut steps = 0;
    let mut t = t0;
    for _ in 0..30 {
        t += Duration::from_millis(8);
        let ev = ScrollEvent {
            position: point(px(0.0), px(0.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(4.0))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        };
        if let Some(step) = filmstrip_scroll_step(&ev, &mut strip, t) {
            assert_eq!(step, 1);
            steps += 1;
        }
    }
    assert!((1..=2).contains(&steps), "30 帧小像素滚动仅切图 1~2 次，实际 {steps}");
    // 静默冷却后新手势可再切一次。
    t += Duration::from_millis(300);
    let start_ev = ScrollEvent {
        position: point(px(0.0), px(0.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(0.0))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Started,
        source: ScrollSource::Pointer,
    };
    let _ = filmstrip_scroll_step(&start_ev, &mut strip, t);
    let move_ev = ScrollEvent {
        position: point(px(0.0), px(0.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(10.0))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    let mut more = 0;
    for _ in 0..10 {
        t += Duration::from_millis(8);
        if filmstrip_scroll_step(&move_ev, &mut strip, t).is_some() {
            more += 1;
        }
    }
    assert_eq!(more, 1);
    // 鼠标滚轮离散档位：每档切一张。
    let wheel = ScrollEvent {
        position: point(px(0.0), px(0.0)),
        delta: ScrollDelta::Lines(point(0.0, -3.0)),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    assert_eq!(filmstrip_scroll_step(&wheel, &mut strip, t + Duration::from_millis(16)), Some(-1));
}

// ---------- 10. 预览工具栏：缩放模式选中态与固定宽度预留 ----------

#[::core::prelude::v1::test]
fn zoom_mode_distinguishes_fit_and_actual_at_exactly_one_hundred_percent() {
    // 小图/恰好满窗：适应倍率就是 100%，仍要按用户选择区分「适应」与「1:1」。
    let exact = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 300.0, 200.0),
        Some((300.0, 200.0)),
    );
    approx(exact.base_scale(), 1.0, 1e-5);
    let mut state = ImageViewerState::new();
    state.sync_viewport(&exact);
    approx(state.scale, 1.0, 1e-5);
    assert!(
        state.is_fit(&exact) && !state.is_actual(&exact),
        "初始/适应态只亮适应"
    );
    assert_eq!(state.mode, ViewerZoomMode::Fit);

    state.set_actual(&exact);
    approx(state.scale, 1.0, 1e-5);
    assert!(
        !state.is_fit(&exact) && state.is_actual(&exact),
        "适应恰巧 100% 时点 1:1 必须亮 1:1，不能同时高亮两项"
    );
    assert_eq!(state.mode, ViewerZoomMode::Actual);

    // 视口变大后仍保持 1:1 选择，不被适应倍率数值巧合改写。
    let larger = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 600.0, 400.0),
        Some((300.0, 200.0)),
    );
    state.sync_viewport(&larger);
    assert!(!state.is_fit(&larger) && state.is_actual(&larger));
    approx(state.scale, 1.0, 1e-5);

    // 再点适应：按可用空间重算并只亮适应。
    state.reset_fit(&larger);
    approx(state.scale, larger.base_scale(), 1e-5);
    assert!(state.is_fit(&larger) && !state.is_actual(&larger));

    // 大图手动放到 80% / 100%：都取消适应高亮，但不把数值 100% 当作 1:1 选择。
    let large_img = lightbox((2000.0, 1000.0));
    state.sync_viewport(&large_img);
    assert!(state.is_fit(&large_img));
    state.zoom_to_about(&large_img, 0.8, large_img.center());
    assert!(
        !state.is_fit(&large_img) && !state.is_actual(&large_img),
        "从适应手动放到 80% 必须取消适应高亮且不误亮 1:1"
    );
    assert_eq!(state.mode, ViewerZoomMode::Manual);
    state.zoom_to_about(&large_img, 1.0, large_img.center());
    assert!(
        !state.is_fit(&large_img) && !state.is_actual(&large_img),
        "手动落到 100% 仍是手动缩放，不亮 1:1"
    );
    state.set_actual(&large_img);
    assert!(!state.is_fit(&large_img) && state.is_actual(&large_img));
    state.reset_fit(&large_img);
    approx(state.scale, large_img.base_scale(), 1e-5);
    assert!(state.is_fit(&large_img) && !state.is_actual(&large_img));

    // 手动缩小到下限：回到适应态并居中。
    state.zoom_to_about(&large_img, 0.2, large_img.center());
    assert!(large_img.is_at_fit(state.scale));
    assert!(state.is_fit(&large_img) && !state.is_actual(&large_img));

    // Cmd/Ctrl+0 在适应恰巧 100% 时也能在两种选择间切换。
    let mut toggled = ImageViewerState::new();
    toggled.sync_viewport(&exact);
    toggled.toggle_actual(&exact);
    assert!(toggled.is_actual(&exact) && !toggled.is_fit(&exact));
    toggled.toggle_actual(&exact);
    assert!(toggled.is_fit(&exact) && !toggled.is_actual(&exact));
}

#[::core::prelude::v1::test]
fn preview_toolbar_reserves_fixed_width_for_counter_and_zoom_digits() {
    use crate::ui::overlay::{QUICKLOOK_ZOOM_PILL_W, quicklook_counter_width};
    // 同一总数下任意序号的预留宽度恒定：9 / 11 与 10 / 11 不左右跳动。
    let w2 = quicklook_counter_width(11);
    assert_eq!(quicklook_counter_width(1), w2);
    assert_eq!(quicklook_counter_width(9), w2);
    assert_eq!(quicklook_counter_width(10), w2);
    assert_eq!(quicklook_counter_width(11), w2);
    assert!(w2 >= 49.0);
    // 三位数序号一次性加宽，不再随序号位数变化。
    let w3 = quicklook_counter_width(120);
    assert!(w3 > w2);
    assert_eq!(quicklook_counter_width(100), w3);
    assert_eq!(quicklook_counter_width(120), w3);
    // 百分比固定宽度足够容纳跨两位数/三位数/四位数（如 100%、125%、1000%）。
    assert!(QUICKLOOK_ZOOM_PILL_W >= 46.0);
}

#[::core::prelude::v1::test]
fn preview_toolbar_is_opaque_keeps_buttons_fixed_and_preserves_background_state() {
    let pill = include_str!("../../src/ui/shared/pill.rs");
    let opaque = pill
        .split_once("pub(crate) fn media_capsule_opaque")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    assert!(
        opaque.contains("0x1E2023, 1.0"),
        "快看/详情工具栏胶囊必须使用不透明深色底，避免下层内容透出重影"
    );

    let ql = include_str!("../../src/ui/overlay/quicklook_image.rs");
    assert!(
        ql.contains("media_capsule_opaque()"),
        "预览工具栏必须走不透底胶囊"
    );
    assert!(
        !ql.contains("media_capsule()"),
        "预览工具栏不得回退到半透明胶囊"
    );
    assert!(
        ql.contains("quicklook_counter_width(total)"),
        "序号宽度必须按总数预留"
    );
    assert!(
        ql.contains("QUICKLOOK_ZOOM_PILL_W"),
        "百分比必须预留固定宽度"
    );

    let controls = ql.split_once("fn image_zoom_controls").unwrap().1;
    for banned in [
        "collection.",
        "selection",
        "history",
        "undo",
        "trash",
        "bg::",
        "tasks",
    ] {
        assert!(
            !controls.contains(banned),
            "预览工具栏交互不得触碰后台选区/历史/任务：{banned}"
        );
    }

    // 工具栏动作只改查看器状态，绝不改主库选区、历史、任务或落盘。
    let zoom = include_str!("../../src/app/preview_zoom.rs");
    for name in [
        "toggle_overlay_checkerboard",
        "overlay_zoom_step",
        "overlay_reset_fit",
        "overlay_set_actual",
    ] {
        let body = zoom
            .split_once(&format!("fn {name}"))
            .unwrap()
            .1
            .split_once("\n    }\n")
            .unwrap()
            .0;
        for banned in [
            "collection",
            "selection",
            "history",
            "undo",
            "trash",
            "bg::",
            "tasks",
        ] {
            assert!(
                !body.contains(banned),
                "{name} 不得触碰后台选区/历史/任务：{banned}"
            );
        }
    }
}
