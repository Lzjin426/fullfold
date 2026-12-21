//! 跨组件接线守卫。原生遮挡和输入法另做真窗口验收。
use crate::state::video::VideoState;

#[test]
fn late_proxy_reply_cannot_complete_another_test_or_overwrite_direct_mode() {
    let mut state = VideoState::default();
    state.proxy_request = Some(2);
    state.finish_proxy_test(1, true, Ok("late".into()));
    assert_eq!(state.proxy_request, Some(2));
    assert!(state.proxy_result.is_none());
    state.finish_proxy_test(2, false, Ok("stale".into()));
    assert!(state.proxy_request.is_none() && state.proxy_result.is_none());
    state.proxy_request = Some(3);
    state.finish_proxy_test(3, true, Ok("current".into()));
    state.finish_proxy_test(2, true, Err("old".into()));
    assert_eq!(state.proxy_result, Some(Ok("current".into())));
}

#[test]
fn live_control_stays_in_bottom_row_with_optional_divider_and_read_only_scale() {
    let ql = include_str!("../../src/ui/overlay/quicklook_image.rs");
    let live = include_str!("../../src/ui/overlay/live_photo.rs");
    let compare = include_str!("../../src/ui/compare_window/view.rs");
    let compare_live = include_str!("../../src/ui/compare_window/compare_live.rs");
    for source in [live, compare_live] {
        let btn = source
            .split_once("media_live_button(")
            .unwrap()
            .1
            .split_once(".on_click(")
            .unwrap()
            .0;
        assert!(!btn.contains(".absolute()"));
    }
    assert!(
        compare.contains(".bottom(px(COMPARE_OVERLAY_INSET)).right(px(COMPARE_OVERLAY_INSET))")
    );
    let controls = ql.split_once("fn image_zoom_controls").unwrap().1;
    let (before, after) = controls
        .split_once("if quicklook && let Some(live)")
        .unwrap();
    assert!(before.contains("quicklook && total > 1"));
    assert!(after.contains("ctrl.child(live).child("));
    let scale = after
        .split_once("ql:zoom-pill")
        .unwrap()
        .1
        .split_once("ql:zoom-in")
        .unwrap()
        .0;
    assert!(!scale.contains("on_click") && !scale.contains("cursor_pointer"));
    assert!(controls.contains("self.overlay_is_fit()"));
    let detail = include_str!("../../src/ui/detail_view.rs");
    assert!(detail.contains("(!is_video).then(") && detail.contains("self.image_zoom_controls("));
    assert!(!detail.contains("content_w - 1.0"));
    assert!(!include_str!("../../src/app/preview_zoom.rs").contains("content_w - 1.0"));
}

#[test]
fn destructive_commands_stay_behind_review_and_never_read_visible_selection() {
    let actions = include_str!("../../src/ui/inspector/actions.rs");
    let open = actions
        .split_once("fn open_confirm_empty_trash_dialog")
        .unwrap()
        .1
        .split_once("pub fn ")
        .unwrap()
        .0;
    assert!(!open.contains("trash_total()") && open.contains("expected: None"));
    assert!(actions.contains("expected: Some(expected)"));
    let worker = include_str!("../../src/bg/trash_ops.rs");
    assert!(
        worker.contains("backend_library_stamp(b) == stamp") && worker.contains("purge_confirmed")
    );
    let menu = include_str!("../../src/ui/overlay/menu.rs");
    let restore = menu
        .split_once("MenuEntry::RestoreAll")
        .unwrap()
        .1
        .split_once("MenuEntry::EmptyTrash")
        .unwrap()
        .0;
    assert!(restore.contains("restore_all_trash") && !restore.contains("collection.items"));
    for source in [
        include_str!("../../src/app/keyboard.rs"),
        include_str!("../../src/ui/overlay/dialog.rs"),
    ] {
        assert!(source.contains(".danger_key(ev, cx)"));
    }
}

#[test]
fn filters_batch_and_inspector_share_their_targets() {
    let filter = include_str!("../../src/ui/content/compact_filter.rs");
    let clear = filter
        .split_once("pop:filter:clear")
        .unwrap()
        .1
        .split_once("menu.block()")
        .unwrap()
        .0;
    assert!(clear.contains("conds.clear()"));
    assert!(!clear.contains("search_text.clear()") && !clear.contains("apply_filter_sort"));
    let batch = include_str!("../../src/ui/search_panel/batch.rs");
    assert!(!batch.contains("shared_backend"));
    assert!(
        batch.contains("add_items_to_folder(ids, id, cx)")
            && batch.contains("else if create.is_some()")
    );
    let gallery = include_str!("../../src/ui/quiet_gallery/gallery.rs");
    assert!(gallery.contains("!apple_active && !batch_visible"));
    assert!(gallery.contains("APPLE_FOOTER_H") && gallery.contains("tile_rect_probe"));
    assert!(include_str!("../../src/ui/inspector/popovers.rs").contains("measured.is_none()"));
    assert!(include_str!("../../src/ui/content/clip_images.rs").contains("if !busy {"));
}

#[test]
fn shared_surfaces_preserve_visual_boundaries_and_preferences() {
    for p in [
        crate::palette::Palette::light(),
        crate::palette::Palette::dark(),
    ] {
        // 玻璃态直接叠加半透明分隔色：alpha < 1 且不等于不透明混白。
        let glass_edge = crate::ui::shared::pill::sidebar_edge(&p, true);
        assert_eq!(glass_edge, p.divider);
        assert!(glass_edge.a > 0.0 && glass_edge.a < 1.0);
        assert_ne!(glass_edge.a, 1.0);
        // 实色回退态保持不透明收边。
        let solid_edge = crate::ui::shared::pill::sidebar_edge(&p, false);
        assert_eq!(solid_edge.a, 1.);
        assert_eq!(
            solid_edge,
            gpui_kit::Hsla { a: 1.0, ..crate::palette::mix(p.canvas, p.divider, p.divider.a) }
        );
        assert_ne!(solid_edge, glass_edge);
    }
    let sidebar = include_str!("../../src/ui/sidebar/mod.rs");
    assert!(sidebar.contains("let glass_surface = crate::palette::glass_enabled() && !fullscreen;"));
    assert!(sidebar.contains("sidebar_edge(&p, glass_surface)"));
    assert!(!include_str!("../../src/native_glass.rs").contains("UNDERLAP"));
    assert!(!include_str!("../../src/ui/onboarding_new.rs").contains("SPACE_6 + 1."));
    assert!(
        !include_str!("../../src/ui/content/rows.rs")
            .contains("border_color(alpha_mul(p.accent, 0.5))")
    );
    assert!(
        include_str!("../../src/ui/settings/feedback.rs")
            .contains("endpoint_configured && submit_state.allows_submit()")
    );
    let keys = include_str!("../../src/ui/settings/shortcuts.rs");
    assert!(keys.contains("shortcut_reset_undo") && keys.contains("shortcut_overrides.len()"));
    let shell = include_str!("../../src/ui/settings/shell.rs");
    assert!(shell.contains("settings_ext_disconnect.take()"));
}
