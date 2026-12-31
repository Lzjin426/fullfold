//! InlineVideo 菜单：停播语义、自适应宽度、定位与 overlay 常驻回归测试。

use std::path::PathBuf;

use gpui_kit::{Point, Pixels, point, px};

use super::*;
use crate::{ContextMenu, ContextMenuKind};
use crate::overlay_pos::SAFE_MARGIN;
use crate::platform::webview::LogicalRect;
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
fn inline_video_stays_active_under_overlay_menus_and_only_teardowns_on_scope_change() {
    let mut video = VideoState::default();
    video.activate_video("cap_v".to_string(), "v0".to_string());
    video.playback_sec = 12.5;
    // 右键菜单/浮层都画在 overlay 表面：原位视频不因菜单打开而停播或卸载。
    assert!(!crate::AppView::inline_video_should_teardown(true, true));
    assert_eq!(
        video.active_video,
        Some(("cap_v".to_string(), "v0".to_string()))
    );
    assert_eq!(video.playback_sec, 12.5);
    // 切文章 / 切快照 / 平台不支持才卸载。
    assert!(crate::AppView::inline_video_should_teardown(false, true));
    assert!(crate::AppView::inline_video_should_teardown(true, false));
    if crate::AppView::inline_video_should_teardown(false, true) {
        video.deactivate_video();
    }
    assert!(video.active_video.is_none());
}

#[::core::prelude::v1::test]
fn inline_menu_placement_clamps_inside_safe_area_without_clip_rects() {
    let active: VideoKey = ("cap_v".to_string(), "v0".to_string());
    let menu = inline_menu("cap_v", "v0", true);
    let (vw, vh) = (1280.0, 800.0);
    let plan = inline_video_menu_plan_for(Some(&menu), Some(&active), vw).unwrap();
    let placement = place_inline_video_menu(
        &plan,
        (menu.pos.x.as_f32(), menu.pos.y.as_f32()),
        (vw, vh),
    );
    assert!(placement.x >= SAFE_MARGIN - 0.01);
    assert!(placement.y >= SAFE_MARGIN - 0.01);
    assert!(placement.x + placement.width <= vw - SAFE_MARGIN + 0.01);
    assert!(placement.y + placement.height <= vh - SAFE_MARGIN + 0.01);

    let narrow = place_inline_video_menu(
        &plan,
        (320.0, 600.0),
        (360.0, 640.0),
    );
    assert!(narrow.x >= SAFE_MARGIN - 0.01, "{narrow:?}");
    assert!(narrow.x + narrow.width <= 360.0 - SAFE_MARGIN + 0.01, "{narrow:?}");
    assert!(narrow.y >= SAFE_MARGIN - 0.01, "{narrow:?}");
    assert!(narrow.y + narrow.height <= 640.0 - SAFE_MARGIN + 0.01, "{narrow:?}");
    // 菜单几何与实测排除路径已移除：仍能稳定预测矩形供 overlay 排布。
    let rect = LogicalRect::new(narrow.x, narrow.y, narrow.width, narrow.height);
    assert!(rect.w > 1.0 && rect.h > 1.0);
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
