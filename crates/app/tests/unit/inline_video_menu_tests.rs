//! InlineVideo 菜单：停播豁免、自适应宽度与原生层排除矩形回归测试。

use std::path::PathBuf;

use gpui_kit::{Point, Pixels, point, px};

use super::*;
use crate::{ContextMenu, ContextMenuKind};
use crate::overlay_pos::SAFE_MARGIN;
use crate::platform::webview::{
    LogicalRect, OcclusionInput, intersect_logical_rects, should_show_webview,
    subtract_logical_rects,
};
use crate::state::video::{VideoKey, VideoState};
use crate::ui::menu::{fitted_menu_width, menu_item_content_width};
use crate::ui::metrics::menu as m;

fn menu_pos(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

fn inline_menu(item_id: &str, video_id: &str, ready: bool) -> ContextMenu {
    ContextMenu {
        kind: ContextMenuKind::InlineVideo {
            item_id: item_id.to_string(),
            video_id: video_id.to_string(),
            is_first_video: true,
            ready,
            file_path: ready.then(|| PathBuf::from("files/video.mp4")),
            source_url: Some("https://example.com/post/1".to_string()),
            bytes: 240_857_907,
        },
        pos: menu_pos(320.0, 240.0),
    }
}

fn base_video_occlusion(context_menu: bool) -> OcclusionInput {
    OcclusionInput {
        space_clips: true,
        mode_video: true,
        is_video: true,
        context_menu,
        ..Default::default()
    }
}

#[::core::prelude::v1::test]
fn fitted_width_expands_for_long_cjk_and_english_bytes_labels() {
    let long_labels = [
        "删除本地视频仅留封面（229.7 MB）",
        "删除本地视频仅留封面 (229.7 MB)",
        "Delete local video, keep poster (229.7 MB)",
    ];
    for label in long_labels {
        let content = menu_item_content_width(label, None);
        let width = fitted_menu_width(content, 1280.0);
        assert!(width > m::WIDTH, "{label} 应放宽菜单，而不是停在最小宽度");
        assert!(width <= m::MAX_WIDTH, "{label} 不应无限撑宽: {width}");
        assert!(
            width >= content + m::PANEL_PAD * 2.0 + m::FIT_PAD - 0.01,
            "{label} 必须完整容纳文案与图标: {width} vs {content}"
        );
    }
    // 短菜单保持原有视觉最小宽度，不被异常撑宽。
    assert_eq!(
        fitted_menu_width(menu_item_content_width("打开", None), 1280.0),
        m::WIDTH
    );
    // 带快捷键时把图标、快捷键与间距一起计入。
    let with_shortcut = menu_item_content_width("打开阅读", Some("Space"));
    assert!(with_shortcut > menu_item_content_width("打开阅读", None));
    // 窄窗按视口安全宽夹紧，绝不溢出两侧。
    let long_content = menu_item_content_width(long_labels[2], None);
    for viewport_w in [360.0, 300.0, 200.0] {
        let width = fitted_menu_width(long_content, viewport_w);
        let safe_w = (viewport_w - SAFE_MARGIN * 2.0).max(1.0);
        assert!(width <= safe_w + 0.01, "窄窗 {viewport_w}: {width} > {safe_w}");
        assert!(width <= m::MAX_WIDTH);
    }
}

#[::core::prelude::v1::test]
fn plan_rows_and_width_cover_trim_bytes_label_and_states() {
    let plan = build_inline_video_menu_plan(true, true, true, true, 240_857_907, 1280.0);
    let actions: Vec<_> = plan
        .blocks
        .iter()
        .flatten()
        .map(|row| row.action)
        .collect();
    assert_eq!(
        actions,
        vec![
            InlineVideoMenuAction::Stop,
            InlineVideoMenuAction::Reveal,
            InlineVideoMenuAction::OpenSystemPlayer,
            InlineVideoMenuAction::Redownload,
            InlineVideoMenuAction::CopyLink,
            InlineVideoMenuAction::Trim,
        ]
    );
    let trim = plan
        .blocks
        .iter()
        .flatten()
        .find(|row| row.action == InlineVideoMenuAction::Trim)
        .unwrap();
    assert!(trim.label.contains("229.7 MB"), "{}", trim.label);
    let trim_content = menu_item_content_width(&trim.label, None);
    assert!(plan.width > m::WIDTH, "末项长文案必须放宽菜单宽度");
    assert!(plan.width <= m::MAX_WIDTH);
    assert!(plan.width >= trim_content + m::PANEL_PAD * 2.0 + m::FIT_PAD - 0.01);
    // 两块：主块 5 行 + 分隔 9 + 末项 1 行 + 上下内边距 10。
    assert_eq!(
        plan.height,
        m::PANEL_PAD * 2.0 + 6.0 * m::ROW_H + m::SEP_H
    );

    // 不同字节大小（B / KB / MB / GB）都按实际计费文案计算，且末项完整容纳。
    for bytes in [512u64, 23_634_477, 240_857_907, 3_221_225_472] {
        let size_plan = build_inline_video_menu_plan(false, false, false, false, bytes, 1280.0);
        assert_eq!(size_plan.width, m::WIDTH, "未就绪态只有短行菜单");
        let trim_plan = build_inline_video_menu_plan(false, true, true, false, bytes, 1280.0);
        let trim_row = trim_plan
            .blocks
            .iter()
            .flatten()
            .find(|row| row.action == InlineVideoMenuAction::Trim)
            .unwrap();
        assert!(
            trim_row.label.contains(&crate::video_intake::bytes_label(bytes)),
            "{}",
            trim_row.label
        );
        let content = menu_item_content_width(&trim_row.label, None);
        assert!(trim_plan.width >= content + m::PANEL_PAD * 2.0 + m::FIT_PAD - 0.01);
        assert!(trim_plan.width <= m::MAX_WIDTH);
    }

    let idle = build_inline_video_menu_plan(false, false, false, false, 0, 1280.0);
    let idle_actions: Vec<_> = idle
        .blocks
        .iter()
        .flatten()
        .map(|row| row.action)
        .collect();
    assert_eq!(idle_actions, vec![InlineVideoMenuAction::Download]);
    assert_eq!(idle.width, m::WIDTH, "单行短菜单不撑宽");
    assert_eq!(idle.height, m::PANEL_PAD * 2.0 + m::ROW_H);

    let inactive_ready = build_inline_video_menu_plan(false, true, true, false, 0, 1280.0);
    let ready_actions: Vec<_> = inactive_ready
        .blocks
        .iter()
        .flatten()
        .map(|row| row.action)
        .collect();
    assert_eq!(
        ready_actions,
        vec![
            InlineVideoMenuAction::Reveal,
            InlineVideoMenuAction::OpenSystemPlayer,
            InlineVideoMenuAction::Redownload,
            InlineVideoMenuAction::Trim,
        ],
        "非播放态不出现「收起播放器」"
    );
}

#[::core::prelude::v1::test]
fn menu_actions_keep_playback_stop_semantics() {
    for action in [
        InlineVideoMenuAction::Stop,
        InlineVideoMenuAction::OpenSystemPlayer,
        InlineVideoMenuAction::Redownload,
        InlineVideoMenuAction::Trim,
    ] {
        assert!(action.stops_playback(), "{action:?} 必须按要求停播");
    }
    for action in [
        InlineVideoMenuAction::Reveal,
        InlineVideoMenuAction::Download,
        InlineVideoMenuAction::CopyLink,
    ] {
        assert!(!action.stops_playback(), "{action:?} 不应误停播");
    }
}

#[::core::prelude::v1::test]
fn inline_menu_does_not_occlude_active_video_but_other_menus_do() {
    let active: VideoKey = ("cap_v".to_string(), "v0".to_string());
    let inline = inline_menu("cap_v", "v0", true);
    let ordinary = ContextMenu {
        kind: ContextMenuKind::Item("cap_v".to_string()),
        pos: inline.pos,
    };

    assert!(!context_menu_occludes_webview(
        Some(&inline),
        Some(&active),
        true
    ));
    assert!(!context_menu_occludes_webview(None, Some(&active), true));
    // 非视频模式、非当前活跃视频、以及普通菜单都必须维持原遮挡语义。
    assert!(context_menu_occludes_webview(
        Some(&inline),
        Some(&active),
        false
    ));
    assert!(context_menu_occludes_webview(Some(&inline), None, true));
    assert!(context_menu_occludes_webview(
        Some(&inline),
        Some(&("cap_v".to_string(), "v1".to_string())),
        true
    ));
    assert!(context_menu_occludes_webview(
        Some(&ordinary),
        Some(&active),
        true
    ));

    // 真实生产裁决链：InlineVideo 菜单不触发 teardown，active_video 与进度保持；
    // 普通菜单仍隐藏原生层并走原 teardown。
    let mut video = VideoState::default();
    video.activate_video("cap_v".to_string(), "v0".to_string());
    video.playback_sec = 12.5;
    let occludes = context_menu_occludes_webview(
        Some(&inline),
        video.active_video.as_ref(),
        true,
    );
    let occluded = !should_show_webview(&base_video_occlusion(occludes));
    assert!(!occluded);
    if crate::AppView::inline_video_should_teardown(true, true, occluded) {
        video.deactivate_video();
    }
    assert_eq!(
        video.active_video,
        Some(("cap_v".to_string(), "v0".to_string()))
    );
    assert_eq!(video.playback_sec, 12.5);

    let occludes = context_menu_occludes_webview(
        Some(&ordinary),
        video.active_video.as_ref(),
        true,
    );
    let occluded = !should_show_webview(&base_video_occlusion(occludes));
    assert!(occluded);
    if crate::AppView::inline_video_should_teardown(true, true, occluded) {
        video.deactivate_video();
    }
    assert!(video.active_video.is_none());
}

#[::core::prelude::v1::test]
fn exclude_rects_match_menu_geometry_and_clear_when_closed() {
    let active: VideoKey = ("cap_v".to_string(), "v0".to_string());
    let menu = inline_menu("cap_v", "v0", true);
    let (vw, vh) = (1280.0, 800.0);
    let plan = inline_video_menu_plan_for(Some(&menu), Some(&active), vw).unwrap();
    let placement = place_inline_video_menu(
        &plan,
        (menu.pos.x.as_f32(), menu.pos.y.as_f32()),
        (vw, vh),
    );
    let rects = inline_video_menu_exclude_rects(Some(&menu), Some(&active), None, vw, vh);
    assert_eq!(
        rects,
        vec![LogicalRect::new(
            placement.x,
            placement.y,
            placement.width,
            placement.height
        )],
        "排除矩形必须与渲染计划同一份几何"
    );
    let menu_rect = rects[0];
    assert!(menu_rect.x >= SAFE_MARGIN - 0.01);
    assert!(menu_rect.y >= SAFE_MARGIN - 0.01);
    assert!(menu_rect.x + menu_rect.w <= vw - SAFE_MARGIN + 0.01);
    assert!(menu_rect.y + menu_rect.h <= vh - SAFE_MARGIN + 0.01);

    // 模拟 layout.rs 的 clip_rects：扣掉菜单矩形后无残片覆盖菜单，且总面积守恒。
    let keep = LogicalRect::new(120.0, 100.0, 640.0, 420.0);
    let pieces = subtract_logical_rects(keep, &rects);
    for piece in &pieces {
        assert!(
            intersect_logical_rects(*piece, menu_rect).is_none(),
            "裁后片段仍覆盖菜单: {piece:?}"
        );
    }
    let overlap = intersect_logical_rects(keep, menu_rect)
        .map_or(0.0, |r| r.w * r.h);
    let remaining: f32 = pieces.iter().map(|p| p.w * p.h).sum();
    assert!((remaining + overlap - keep.w * keep.h).abs() < 0.5);

    // 关闭菜单后完全不残留。
    let closed = inline_video_menu_exclude_rects(None, Some(&active), None, vw, vh);
    assert!(closed.is_empty());
    assert_eq!(subtract_logical_rects(keep, &closed), vec![keep]);

    // 非 InlineVideo 菜单不生成该排除矩形（仍走整层遮挡）。
    let ordinary = ContextMenu {
        kind: ContextMenuKind::Item("cap_v".to_string()),
        pos: menu.pos,
    };
    assert!(inline_video_menu_exclude_rects(
        Some(&ordinary),
        Some(&active),
        None,
        vw,
        vh
    )
    .is_empty());
    // 菜单内容随播放态变化，计划与排除矩形同步使用同一状态。
    let idle_menu = inline_menu("cap_v", "v0", false);
    let idle_plan = inline_video_menu_plan_for(Some(&idle_menu), Some(&active), vw).unwrap();
    let idle_rects =
        inline_video_menu_exclude_rects(Some(&idle_menu), Some(&active), None, vw, vh);
    let idle_placement = place_inline_video_menu(
        &idle_plan,
        (idle_menu.pos.x.as_f32(), idle_menu.pos.y.as_f32()),
        (vw, vh),
    );
    assert_eq!(
        idle_rects,
        vec![LogicalRect::new(
            idle_placement.x,
            idle_placement.y,
            idle_placement.width,
            idle_placement.height
        )]
    );
}

#[::core::prelude::v1::test]
fn narrow_window_clamps_menu_rect_inside_safe_area() {
    let active: VideoKey = ("cap_v".to_string(), "v0".to_string());
    let mut menu = inline_menu("cap_v", "v0", true);
    menu.pos = menu_pos(320.0, 600.0);
    let (vw, vh) = (360.0, 640.0);
    let rects = inline_video_menu_exclude_rects(Some(&menu), Some(&active), None, vw, vh);
    let rect = rects[0];
    assert!(rect.x >= SAFE_MARGIN - 0.01, "{rect:?}");
    assert!(rect.x + rect.w <= vw - SAFE_MARGIN + 0.01, "{rect:?}");
    assert!(rect.y >= SAFE_MARGIN - 0.01, "{rect:?}");
    assert!(rect.y + rect.h <= vh - SAFE_MARGIN + 0.01, "{rect:?}");
}

#[::core::prelude::v1::test]
fn measured_menu_bounds_take_priority_and_fallback_clamp() {
    let active: VideoKey = ("cap_v".to_string(), "v0".to_string());
    let menu = inline_menu("cap_v", "v0", true);
    let (vw, vh) = (1280.0, 800.0);
    let plan = inline_video_menu_plan_for(Some(&menu), Some(&active), vw).unwrap();
    let placed = place_inline_video_menu(
        &plan,
        (menu.pos.x.as_f32(), menu.pos.y.as_f32()),
        (vw, vh),
    );
    let plan_rect = LogicalRect::new(placed.x, placed.y, placed.width, placed.height);

    // 实测 bounds 与计划不同（例如面板 1px 边框带来的高度差）时以实测为准。
    let measured = LogicalRect::new(placed.x, placed.y, placed.width, placed.height + 2.0);
    assert_ne!(measured, plan_rect);
    let rects =
        inline_video_menu_exclude_rects(Some(&menu), Some(&active), Some(measured), vw, vh);
    assert_eq!(rects, vec![measured]);

    // 无效 / 零尺寸 / 非有限实测回退计划矩形，不生成畸形洞。
    for invalid in [
        LogicalRect::new(measured.x, measured.y, 0.0, measured.h),
        LogicalRect::new(measured.x, measured.y, measured.w, 0.4),
        LogicalRect::new(f32::NAN, measured.y, measured.w, measured.h),
        LogicalRect::new(measured.x, measured.y, f32::INFINITY, measured.h),
    ] {
        let rects = inline_video_menu_exclude_rects(
            Some(&menu),
            Some(&active),
            Some(invalid),
            vw,
            vh,
        );
        assert_eq!(rects, vec![plan_rect], "invalid measured: {invalid:?}");
    }

    // 部分越界实测夹紧到视口内；完全越界回退计划矩形。
    let clipped = LogicalRect::new(-10.0, vh - 20.0, 120.0, 60.0);
    let rects = inline_video_menu_exclude_rects(
        Some(&menu),
        Some(&active),
        Some(clipped),
        vw,
        vh,
    );
    assert_eq!(
        rects,
        vec![LogicalRect::new(0.0, vh - 20.0, 110.0, 20.0)],
        "越界实测必须夹紧在视口内"
    );
    let outside = LogicalRect::new(vw + 50.0, 10.0, 80.0, 80.0);
    let rects = inline_video_menu_exclude_rects(
        Some(&menu),
        Some(&active),
        Some(outside),
        vw,
        vh,
    );
    assert_eq!(rects, vec![plan_rect]);

    // 纯函数直接验证：实测优先、无实测回退计划。
    assert_eq!(
        inline_video_menu_exclude_rect(Some(measured), plan_rect, vw, vh),
        measured
    );
    assert_eq!(
        inline_video_menu_exclude_rect(None, plan_rect, vw, vh),
        plan_rect
    );

    // 用实测矩形扣洞：裁后片段无残片覆盖菜单且面积守恒。
    let keep = LogicalRect::new(120.0, 100.0, 640.0, 420.0);
    let pieces = subtract_logical_rects(keep, &[measured]);
    for piece in &pieces {
        assert!(
            intersect_logical_rects(*piece, measured).is_none(),
            "裁后片段仍覆盖菜单: {piece:?}"
        );
    }
    let overlap = intersect_logical_rects(keep, measured).map_or(0.0, |r| r.w * r.h);
    let remaining: f32 = pieces.iter().map(|p| p.w * p.h).sum();
    assert!((remaining + overlap - keep.w * keep.h).abs() < 0.5);
}

#[::core::prelude::v1::test]
fn video_page_backdrop_uses_dark_stage_and_other_pages_follow_canvas() {
    use crate::palette::{inline_video_stage, with_alpha};

    let stage = inline_video_stage().to_rgb();
    let expected_stage = (
        (stage.r * 255.0).round().clamp(0.0, 255.0) as u8,
        (stage.g * 255.0).round().clamp(0.0, 255.0) as u8,
        (stage.b * 255.0).round().clamp(0.0, 255.0) as u8,
    );
    assert!(
        expected_stage.0 < 64 && expected_stage.1 < 64 && expected_stage.2 < 64,
        "视频舞台底必须是暗色: {expected_stage:?}"
    );
    let light_canvas = with_alpha(0xFFFFFF, 1.0);
    let dark_canvas = with_alpha(0x101114, 1.0);
    // 视频页在浅色/深色主题下都走恒定暗色舞台，不再露画布白底。
    assert_eq!(
        crate::snapshot_webview::webview_backdrop_rgb(true, light_canvas),
        expected_stage
    );
    assert_eq!(
        crate::snapshot_webview::webview_backdrop_rgb(true, dark_canvas),
        expected_stage
    );
    // 非视频页保持跟随画布（浅色白 / 深色深炭黑）。
    assert_eq!(
        crate::snapshot_webview::webview_backdrop_rgb(false, light_canvas),
        (255, 255, 255)
    );
    let dark_rgb = dark_canvas.to_rgb();
    assert_eq!(
        crate::snapshot_webview::webview_backdrop_rgb(false, dark_canvas),
        (
            (dark_rgb.r * 255.0).round().clamp(0.0, 255.0) as u8,
            (dark_rgb.g * 255.0).round().clamp(0.0, 255.0) as u8,
            (dark_rgb.b * 255.0).round().clamp(0.0, 255.0) as u8,
        )
    );
}
