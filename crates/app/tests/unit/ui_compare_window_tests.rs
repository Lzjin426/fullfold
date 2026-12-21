use super::{
    COMPARE_CAPSULE_BTN_H, COMPARE_CAPSULE_H, COMPARE_FALLBACK_SIZE, COMPARE_MAX_H, COMPARE_MAX_W,
    COMPARE_MIN_H, COMPARE_MIN_W, COMPARE_OVERLAY_INSET, COMPARE_PIN_DOT_SIZE,
    CompareOpenDecision, CompareOpenTracker, CompareScreen, DragOutPayload,
    CompareThumbPlan, compare_controls_target, compare_gallery_key, compare_pin_dot_opacity,
    compare_pin_toggled, compare_quiet_key, compare_thumb_plan, compare_thumb_state,
    compare_window_size, drag_release_opens_compare, place_compare_window,
    pointer_outside_viewport,
};
use crate::PreviewAssetState;
use std::path::Path;

#[test]
fn drag_outside_main_window_opens_compare_without_breaking_inner_drop() {
    let vp = (1200.0, 800.0);
    // 窗内侧栏归类投递：无论是否命中内部目标，只要在窗内一律交回原有归类拖拽。
    let inside_sidebar = (136.0, 320.0);
    assert!(!pointer_outside_viewport(inside_sidebar, vp));
    assert!(!drag_release_opens_compare(
        pointer_outside_viewport(inside_sidebar, vp),
        true,
        true,
    ));
    assert!(!drag_release_opens_compare(false, false, true));

    // 越过主窗口边界（右侧/上侧/下侧）松手：单张图片自动打开独立对照窗。
    for pos in [(1201.0, 400.0), (-4.0, 300.0), (600.0, -2.0), (600.0, 801.0)] {
        let outside = pointer_outside_viewport(pos, vp);
        assert!(outside, "位置 {pos:?} 应判定为越出主窗口视口");
        assert!(drag_release_opens_compare(outside, false, true));
    }
    // 多选/非图片拖出窗外不打开对照窗（也不产生任何桌面副本）。
    assert!(!drag_release_opens_compare(true, false, false));
}

#[test]
fn compare_window_size_follows_aspect_and_stays_in_bounds() {
    // 常见比例：宽高比误差不超过 ±1px 的四舍五入。
    for (dims, ratio) in [
        ((3000u32, 2000u32), 3.0 / 2.0),
        ((1920, 1080), 16.0 / 9.0),
        ((1000, 500), 2.0),
        ((900, 1200), 0.75),
    ] {
        let (w, h) = compare_window_size(Some(dims));
        assert!(
            (COMPARE_MIN_W..=COMPARE_MAX_W).contains(&w)
                && (COMPARE_MIN_H..=COMPARE_MAX_H).contains(&h),
            "{dims:?} -> {w}x{h} 超出 480×360～960×760"
        );
        assert!(
            (w / h - ratio).abs() < 0.01,
            "{dims:?} -> {w}x{h} 宽高比偏离原图 {ratio}"
        );
    }
    // 小图不放大糊屏：600×400 保持原尺寸附近。
    assert_eq!(compare_window_size(Some((600, 400))), (600.0, 400.0));
    // 极小图抬到最小画布但仍保持方形。
    assert_eq!(compare_window_size(Some((200, 200))), (480.0, 480.0));
    // 无尺寸信息回退默认尺寸。
    assert_eq!(compare_window_size(None), COMPARE_FALLBACK_SIZE);
    assert_eq!(compare_window_size(Some((0, 0))), COMPARE_FALLBACK_SIZE);
}

#[test]
fn duplicate_open_deduplicates_per_image_and_respects_inflight() {
    let mut tracker = CompareOpenTracker::default();
    let key = compare_gallery_key("img-1");
    assert_eq!(tracker.decision(&key), CompareOpenDecision::OpenNew);
    assert_eq!(tracker.begin(&key), CompareOpenDecision::OpenNew);
    // 异步创建途中再次触发：不重复开窗。
    assert_eq!(tracker.begin(&key), CompareOpenDecision::AlreadyOpening);
    let generation = tracker.generation();
    assert!(tracker.finish(&key, generation));
    // 已打开后再次触发：置前激活已有窗口而非堆叠。
    assert_eq!(tracker.begin(&key), CompareOpenDecision::FocusExisting);
    assert_eq!(tracker.decision(&key), CompareOpenDecision::FocusExisting);
    // 用户关闭窗口后释放键，可以重新打开。
    tracker.release(&key);
    assert_eq!(tracker.decision(&key), CompareOpenDecision::OpenNew);
    // 不同图片（或不同外部仓库路径）各自独立。
    assert_ne!(key, compare_gallery_key("img-2"));
    assert_ne!(
        compare_quiet_key(Path::new("C:/assets/a.png")),
        compare_quiet_key(Path::new("C:/assets/b.png"))
    );
}

#[test]
fn library_switch_clears_windows_and_rejects_late_opens() {
    let mut tracker = CompareOpenTracker::default();
    let gen_before = tracker.generation();
    let open_key = compare_gallery_key("img-open");
    let late_key = compare_gallery_key("img-late");
    assert_eq!(tracker.begin(&open_key), CompareOpenDecision::OpenNew);
    assert!(tracker.finish(&open_key, gen_before));
    assert_eq!(tracker.begin(&late_key), CompareOpenDecision::OpenNew);
    assert_eq!(tracker.keys(), &[open_key.clone()]);

    // 切库：清空全部对照窗键并推进世代。
    let gen_after = tracker.clear_for_library_switch();
    assert_ne!(gen_after, gen_before);
    assert!(tracker.keys().is_empty());
    // 旧库异步创建晚到：世代不匹配必须拒绝（调用方随即关闭迟到窗口）。
    assert!(!tracker.finish(&late_key, gen_before));
    // 旧键在新库中不再被当成已打开。
    assert_eq!(tracker.decision(&open_key), CompareOpenDecision::OpenNew);
    // 新世代可正常打开与登记。
    assert_eq!(tracker.begin(&open_key), CompareOpenDecision::OpenNew);
    assert!(tracker.finish(&open_key, gen_after));
    assert_eq!(tracker.keys(), &[open_key]);
}

#[test]
fn pin_toggle_flips_state() {
    assert!(compare_pin_toggled(false));
    assert!(!compare_pin_toggled(true));
}

#[test]
fn compare_live_click_plan_gives_feedback_and_missing_video_errors() {
    use super::view::compare_live::{
        CompareLiveClickPlan, compare_live_click_plan, fit_compare_viewer_for_live,
    };
    use crate::ui::image_viewer::{ImageViewerState, ViewerRect, ViewerViewport};

    assert_eq!(
        compare_live_click_plan(false, true),
        CompareLiveClickPlan::Unsupported,
        "非 macOS 必须给出平台不支持反馈而非静默返回"
    );
    assert_eq!(
        compare_live_click_plan(true, false),
        CompareLiveClickPlan::MissingCompanion
    );
    assert_eq!(
        compare_live_click_plan(true, true),
        CompareLiveClickPlan::Play
    );

    // 缩放/平移态点击 Live 必须回到适应窗口，不能被下一帧的 not-at-fit 裁掉。
    let vp = ViewerViewport::new(ViewerRect::new(0.0, 0.0, 800.0, 600.0), Some((1600.0, 1200.0)));
    let mut viewer = ImageViewerState::new();
    viewer.sync_viewport(&vp);
    viewer.zoom_to_about(&vp, 2.0, (400.0, 300.0));
    assert!(!viewer.is_fit(&vp));
    assert!(fit_compare_viewer_for_live(&mut viewer, &vp));
    assert!(viewer.is_fit(&vp));
    assert!(!fit_compare_viewer_for_live(&mut viewer, &vp));
}

#[test]
fn drag_payload_key_separation() {
    // 图库与外部仓库载荷是不同类型，外部仓库拖拽不会被侧栏 DragItems 投递目标误收。
    let lib = DragOutPayload::Library(vec!["a".into()]);
    let quiet = DragOutPayload::Quiet(Vec::new());
    assert!(matches!(lib, DragOutPayload::Library(_)));
    assert!(matches!(quiet, DragOutPayload::Quiet(_)));
}

#[test]
fn placement_keeps_window_inside_screen_near_drop_point() {
    let screens = [
        CompareScreen {
            id: 1,
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1040.0,
        },
        CompareScreen {
            id: 2,
            x: 1920.0,
            y: 0.0,
            w: 1280.0,
            h: 1024.0,
        },
    ];
    // 窗口内松手点：以落点为中心。
    let (x, y, id) = place_compare_window((900.0, 400.0), (600.0, 400.0), &screens);
    assert_eq!(id, Some(1));
    assert_eq!((x, y), (600.0, 200.0));
    // 靠近屏幕右缘：整体收进屏幕内，不越界。
    let (x, y, id) = place_compare_window((1900.0, 1000.0), (640.0, 480.0), &screens);
    assert_eq!(id, Some(1));
    assert!(x + 640.0 <= 1920.0 && y + 480.0 <= 1040.0);
    // 落在副屏：选副屏并按副屏坐标钳制。
    let (x, y, id) = place_compare_window((2000.0, 100.0), (480.0, 360.0), &screens);
    assert_eq!(id, Some(2));
    assert!(x >= 1920.0 + 12.0 && x + 480.0 <= 1920.0 + 1280.0);
    assert!(y >= 12.0);
}

#[test]
fn floating_capsule_geometry_and_pin_dot_crossfade() {
    // 右上微浮胶囊：10px 内缩、26px 按钮 + 3px 内边距 + 1px 描边 = 34px，只包裹按钮不拉通栏。
    assert_eq!(COMPARE_OVERLAY_INSET, 10.0);
    assert_eq!(COMPARE_CAPSULE_BTN_H, 26.0);
    assert_eq!(COMPARE_CAPSULE_H, 34.0);
    // 平时态（指针不在窗口内）：悬停控件目标为 0，已置顶蓝点以 0.92 显露。
    assert_eq!(compare_controls_target(false), 0.0);
    assert!((compare_pin_dot_opacity(true, 0.0) - 0.92).abs() < 1e-6);
    assert!((COMPARE_PIN_DOT_SIZE - 8.0).abs() < 1e-6);
    // 悬停态（指针在窗口任意位置）：胶囊浮现；蓝点随胶囊淡出让位。
    assert_eq!(compare_controls_target(true), 1.0);
    assert_eq!(compare_pin_dot_opacity(true, 1.0), 0.0);
    assert!((compare_pin_dot_opacity(true, 0.5) - 0.46).abs() < 1e-5);
    // 未置顶：平时态与悬停态都不出现任何蓝点。
    assert_eq!(compare_pin_dot_opacity(false, 0.0), 0.0);
    assert_eq!(compare_pin_dot_opacity(false, 0.5), 0.0);
}


#[test]
fn compare_thumb_failure_is_explicit_missing_not_infinite_loading() {
    assert!(matches!(
        compare_thumb_state(false, "缩略图生成失败"),
        PreviewAssetState::Loading
    ));
    match compare_thumb_state(true, "缩略图生成失败") {
        PreviewAssetState::Missing(reason) => assert_eq!(reason, "缩略图生成失败"),
        other => panic!("确认失败必须返回 Missing，实际：{other:?}"),
    }
}

#[test]
fn compare_thumb_plan_falls_back_to_512_and_settles_after_both_fail() {
    // 正常路径：优先 1024；1024 缓存命中不发起 512。
    assert_eq!(
        compare_thumb_plan(false, false, false, false),
        CompareThumbPlan::Request1024
    );
    assert_eq!(
        compare_thumb_plan(true, false, false, false),
        CompareThumbPlan::Ready1024
    );
    // 1024 失败后补发 512，不再重复请求 1024；已有 512 缓存直接可用。
    assert_eq!(
        compare_thumb_plan(false, false, true, false),
        CompareThumbPlan::Request512
    );
    assert_eq!(
        compare_thumb_plan(false, true, true, false),
        CompareThumbPlan::Ready512
    );
    // 两档都失败才是明确失败占位，绝不永久 Loading。
    assert_eq!(
        compare_thumb_plan(false, false, true, true),
        CompareThumbPlan::Missing
    );
    match compare_thumb_state(
        compare_thumb_plan(false, false, true, true) == CompareThumbPlan::Missing,
        "缩略图生成失败",
    ) {
        PreviewAssetState::Missing(reason) => assert_eq!(reason, "缩略图生成失败"),
        other => panic!("双失败必须进入 Missing：{other:?}"),
    }
    match compare_thumb_state(
        compare_thumb_plan(false, false, true, false) == CompareThumbPlan::Missing,
        "缩略图生成失败",
    ) {
        PreviewAssetState::Loading => {}
        other => panic!("等待 512 回退时应为 Loading：{other:?}"),
    }
}
