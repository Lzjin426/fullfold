// 不能 `use super::*`：会把 `gpui_kit::*` 里的测试宏带进来遮住 `#[test]`。
use crate::api::{IconKind, IconSpec};
use crate::icon_catalog;
use crate::state::icon_picker::{
    IconPickerTab, IconPickerTarget, color_value_for_index, custom_emoji_feedback,
    estimate_panel_height, folder_color_index, icon_after_color_click, picker_panel_width,
    place_icon_picker,
};
use crate::overlay_pos::{Rect, Side, TRIGGER_GAP};

#[test]
fn color_dots_cover_default_gray_and_uppercase_hex() {
    assert_eq!(folder_color_index(None), 7);
    assert_eq!(folder_color_index(Some("#3b82f6")), 1);
    assert_eq!(folder_color_index(Some("#F59E0B")), 0);
    assert_eq!(folder_color_index(Some("#000000")), 7, "未知色回退默认灰");
    assert_eq!(color_value_for_index(0).as_deref(), Some("#F59E0B"));
    assert_eq!(color_value_for_index(7), None, "默认中性灰不落自定义色");
    assert_eq!(color_value_for_index(42), None);
}

#[test]
fn color_click_keeps_line_icon_and_restores_default_line_from_emoji() {
    let line = IconSpec {
        kind: IconKind::Line,
        value: "star".into(),
    };
    let emoji = IconSpec {
        kind: IconKind::Emoji,
        value: "🎬".into(),
    };
    assert_eq!(icon_after_color_click(Some(&line)), Some(line));
    assert_eq!(icon_after_color_click(Some(&emoji)), None);
    assert_eq!(icon_after_color_click(None), None);
}

#[test]
fn custom_emoji_input_accepts_single_and_composed_emoji_only() {
    for ok in ["⭐", "❤️", "🎬", "👩‍💻", "👍🏽", "🇨🇳", "1️⃣", "🏴󠁧󠁢󠁳󠁣󠁴󠁿"] {
        let (valid, err) = custom_emoji_feedback(&format!("  {ok}  "));
        assert_eq!(valid.as_deref(), Some(ok), "应接受合法 Emoji：{ok}");
        assert!(!err, "合法 Emoji 不报错：{ok}");
    }
    assert_eq!(custom_emoji_feedback("   "), (None, false), "空输入不报错");
    for bad in ["abc", "a", "/tmp/icon.png", "data:image/png;base64,AAAA", "⭐⭐", "🎬🎬"] {
        let (valid, err) = custom_emoji_feedback(bad);
        assert!(valid.is_none(), "应拒绝非法输入：{bad}");
        assert!(err, "非法输入应提示错误：{bad}");
    }
}

#[test]
fn picker_placement_anchors_to_row_right_flips_left_and_scrolls_on_narrow() {
    let view = Rect::new(0.0, 0.0, 1040.0, 660.0);
    let anchor = Rect::new(10.0, 200.0, 204.0, 31.0);
    let placed = place_icon_picker(anchor, (288.0, 380.0), view);
    assert_eq!(placed.side, Side::Right);
    assert!(!placed.flipped);
    assert_eq!(placed.x, anchor.right() + TRIGGER_GAP);
    assert_eq!(placed.y, anchor.y - 8.0);
    assert_eq!(placed.max_height, None);

    let right_anchor = Rect::new(760.0, 200.0, 204.0, 31.0);
    let flipped = place_icon_picker(right_anchor, (288.0, 380.0), view);
    assert_eq!(flipped.side, Side::Left);
    assert!(flipped.flipped);
    assert_eq!(flipped.x, right_anchor.x - TRIGGER_GAP - 288.0);

    // 底部行：纵向夹回安全区，不越出窗口。
    let bottom_anchor = Rect::new(10.0, 620.0, 204.0, 31.0);
    let clamped = place_icon_picker(bottom_anchor, (288.0, 380.0), view);
    assert!(clamped.y + 380.0 <= 660.0 - 16.0 + 0.01);
    assert!(clamped.y >= 16.0);

    // 窄窗：宽度按视口收缩，超高浮层限高供内部滚动，不横向越界。
    let narrow = Rect::new(0.0, 0.0, 320.0, 260.0);
    let anchor = Rect::new(0.0, 100.0, 300.0, 31.0);
    let width = picker_panel_width(320.0);
    assert!(width <= 320.0 - 32.0 + 0.01);
    let narrow_placed = place_icon_picker(anchor, (width, 420.0), narrow);
    assert!(narrow_placed.x >= 16.0);
    assert!(narrow_placed.x + width <= 320.0 - 16.0 + 0.01);
    assert_eq!(narrow_placed.max_height, Some(228.0));
    assert_eq!(narrow_placed.y, 16.0);
    assert_eq!(picker_panel_width(1040.0), 288.0);
}

#[test]
fn panel_height_estimate_tracks_tab_query_and_width() {
    let line = estimate_panel_height(IconPickerTab::Line, "", 288.0);
    let emoji = estimate_panel_height(IconPickerTab::Emoji, "", 288.0);
    let empty = estimate_panel_height(IconPickerTab::Line, "zzzz-no-match", 288.0);
    let narrow = estimate_panel_height(IconPickerTab::Line, "", 220.0);
    assert!(line > 300.0 && emoji > 300.0);
    assert!(emoji > line, "Emoji 页签隐藏色点但增加自定义输入区");
    assert!(empty < line, "无结果时不渲染四组图标");
    assert!(narrow > line, "更窄浮层列数更少、行数更多");
}

#[test]
fn target_anchor_keys_follow_sidebar_row_probes() {
    assert_eq!(
        IconPickerTarget::Folder("fld_01".into()).anchor_key(),
        "nav:folder-row:fld_01"
    );
    assert_eq!(
        IconPickerTarget::Tag("设计".into()).anchor_key(),
        "nav:tag-row:设计"
    );
}

#[test]
fn catalog_matches_core_whitelist_and_searches_bilingual() {
    let ids: Vec<&str> = icon_catalog::ICON_ENTRIES.iter().map(|e| e.id).collect();
    assert_eq!(ids, fullfold_core::LINE_ICON_IDS.to_vec());
    for entry in icon_catalog::ICON_ENTRIES {
        assert!(
            fullfold_core::is_valid_line_icon(entry.id),
            "目录线性图标必须在核心白名单：{}",
            entry.id
        );
        assert!(
            fullfold_core::is_valid_emoji(entry.emoji),
            "目录 Emoji 必须合法：{}",
            entry.emoji
        );
        assert!(icon_catalog::line_svg(entry.id, 18.0).is_some());
    }
    let zh = icon_catalog::grouped_entries("相机");
    assert_eq!(zh.len(), 1);
    assert!(zh[0].1.iter().any(|e| e.id == "camera"));
    let en = icon_catalog::grouped_entries("camera");
    assert!(en[0].1.iter().any(|e| e.id == "camera"));
    assert!(icon_catalog::grouped_entries("zzzz-no-match").is_empty());
    assert_eq!(icon_catalog::grouped_entries("").len(), 4);
}

#[test]
fn sidebar_icon_tooltip_dwell_shows_after_250ms() {
    use crate::hover_intent::{EnterAction, HoverIntent, ICON_DWELL};
    use web_time::Instant;
    let t0 = Instant::now();
    let mut hi = HoverIntent::new();
    assert_eq!(
        hi.enter_with_dwell("sidebar-icon", "nav:folder-icon:a", t0, ICON_DWELL),
        EnterAction::Wait
    );
    assert!(!hi.tick(t0 + std::time::Duration::from_millis(249)));
    assert!(!hi.is_open("nav:folder-icon:a"));
    assert!(hi.tick(t0 + std::time::Duration::from_millis(250)));
    assert!(hi.is_open("nav:folder-icon:a"));
}
