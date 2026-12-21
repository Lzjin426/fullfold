//! 日期、筛选、更多菜单随中栏宽度收纳，隐藏按钮不得丢失动作。
use super::super::apple_header_layout::plan_apple_header;
use super::{
    AppleDateMode, AppleLayoutMode, AppleMediaFilter, ApplePhotosState, Entry, HeaderAction,
};
use fullfold_core::apple_photos::PhotoPermission;

fn actions(entries: Vec<Entry>) -> Vec<HeaderAction> {
    entries
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Row(action, ..) => Some(action),
            _ => None,
        })
        .collect()
}

#[test]
fn available_actions_survive_both_collapse_steps() {
    use HeaderAction::*;
    let state = ApplePhotosState {
        permission: PhotoPermission::Limited,
        date_from: Some((2026, 12, 1)),
        ..Default::default()
    };
    for width in [1200., 759., 332., 331., 240., 180.] {
        let plan = plan_apple_header(width, 32., true);
        let mut all = actions(state.more_entries(plan, false, true));
        if !plan.merge_history {
            all.extend([Back, Forward]);
        }
        if !plan.merge_filter {
            let mut filter = vec![];
            state.filter_entries(&mut filter);
            all.extend(actions(filter));
        }
        let mut expected = vec![
            Back,
            Forward,
            Top,
            Refresh,
            Saver(false),
            Saver(true),
            Manage,
            Media(AppleMediaFilter::All),
            Media(AppleMediaFilter::Videos),
            Media(AppleMediaFilter::Screenshots),
            Hide,
            Recent,
            Imported,
            Clear,
        ];
        expected.extend(AppleDateMode::ALL.map(Mode));
        expected.extend(AppleLayoutMode::ALL.map(Layout));
        assert_eq!(all.len(), expected.len());
        for action in expected {
            assert!(all.contains(&action), "{width}: {action:?}");
        }
        let date = state.date_entries(Some((2026, 12, 1)));
        assert!(date.iter().any(|e| matches!(e, Entry::Range)));
        assert_eq!(actions(date), [AllDates, Years, Year(2026)]);
    }
}

#[test]
fn filter_summary_and_clear_ignore_sidebar_navigation() {
    let mut state = ApplePhotosState {
        selected_album_id: Some("album".into()),
        ..Default::default()
    };
    assert_eq!(state.header_filters().count(), 0);
    let mut filter = vec![];
    state.filter_entries(&mut filter);
    assert!(!actions(filter).contains(&HeaderAction::Clear));
    assert!(
        !actions(state.more_entries(plan_apple_header(1200., 32., false), true, true))
            .contains(&HeaderAction::Manage)
    );
    state.scope_year = Some(2026);
    state.scope_month = Some((2026, 12));
    assert_eq!(state.header_filters().collect::<Vec<_>>(), ["2026.12"]);
    state.scope_year = None;
    state.scope_month = None;
    state.date_to = Some((2026, 12, 12));
    state.hide_screenshots = true;
    state.recently_added_only = true;
    state.imported_only = true;
    state.media_filter = AppleMediaFilter::Videos;
    assert_eq!(state.header_filters().count(), 5);
    state.filter_menu_open = true;
    state.close_header_menus();
    assert!(!state.any_header_menu_open());
    assert_eq!(state.header_filters().count(), 5);
}

#[test]
fn single_header_uses_shared_controls_and_current_trigger_geometry() {
    let bar = include_str!("../../src/ui/quiet_gallery/apple_header.rs");
    let controls = include_str!("../../src/ui/quiet_gallery/apple_header_controls.rs");
    let sidebar = include_str!("../../src/ui/sidebar/apple_sidebar.rs");
    for label in ["全部照片", "个人收藏", "我的相簿"] {
        assert!(!bar.contains(label));
        assert!(sidebar.contains(label));
    }
    for name in ["HeaderMenu::Date", "HeaderMenu::Filter", "HeaderMenu::More"] {
        assert_eq!(bar.matches(name).count(), 1);
    }
    assert!(!bar.contains("icloud_icon"));
    assert!(controls.contains("overlay_pos::place("));
    assert!(controls.contains("bounds.size.width") && controls.contains("bounds.size.height"));
    assert!(controls.contains("trigger.focus(window, cx)"));
    assert!(controls.contains("overlay_key_action("));
}

#[test]
fn date_trigger_always_opens_its_own_menu_with_recent_months_and_range() {
    use super::super::apple_header_controls::HeaderMenu;
    use super::super::apple_timeline::AppleTimelineFilterKey;
    use fullfold_core::quiet_gallery::QuietImage;
    use std::rc::Rc;

    let mut state = ApplePhotosState::default();
    let flat = Rc::new(vec![QuietImage {
        mtime: 1_704_067_200_000,
        ..Default::default()
    }]);
    let key = AppleTimelineFilterKey {
        flat_ptr: Rc::as_ptr(&flat) as usize,
        flat_len: flat.len(),
        view_favorites: false,
        date_mode: state.date_mode,
        scope_year: None,
        scope_month: None,
        date_from: None,
        date_to: None,
        media_filter: AppleMediaFilter::All,
        hide_screenshots: false,
        recently_added_only: false,
        imported_only: false,
        selected_album_id: None,
        albums_revision: 0,
        imported_revision: 0,
    };
    state
        .timeline
        .ensure_groups(&flat, key, None, None, &Default::default());
    for width in [1200., 760., 759., 360., 331., 240., 180.] {
        let plan = plan_apple_header(width, 32., true);
        state.toggle_header_menu(HeaderMenu::More, plan);
        state.toggle_header_menu(HeaderMenu::Date, plan);
        assert!(state.date_jump_open && !state.arrange_menu_open && !state.filter_menu_open);
        assert_eq!(
            state.active_header_menu(plan).map(HeaderMenu::key),
            Some("apple:date-menu")
        );
        let entries = state.date_entries(Some((2024, 1, 1)));
        assert!(entries.iter().any(|e| matches!(e, Entry::Range)));
        use HeaderAction::*;
        assert_eq!(
            actions(entries),
            [AllDates, Years, Year(2024), Month(2024, 1)]
        );
        state.toggle_header_menu(HeaderMenu::Date, plan);
        assert!(!state.any_header_menu_open());
    }
}

#[test]
fn date_probe_is_attached_to_the_same_trigger_that_builds_the_menu() {
    let bar = include_str!("../../src/ui/quiet_gallery/apple_header.rs");
    let controls = include_str!("../../src/ui/quiet_gallery/apple_header_controls.rs");
    let menus = include_str!("../../src/ui/quiet_gallery/apple_header_menus.rs");
    assert!(bar.contains("self.apple_menu_trigger(HeaderMenu::Date, layout"));
    assert!(bar.contains("bar.child(date)"));
    assert!(controls.contains("toggle_header_menu(kind, layout)"));
    assert!(controls.contains("this.ensure_apple_date_inputs(window, cx)"));
    let wrap = controls.split_once("let mut wrap = div()").unwrap().1;
    assert!(wrap.contains(".child(button)") && wrap.contains(".child(anchored_menu(panel))"));
    assert!(wrap.contains("self.build_apple_menu(kind, layout"));
    assert!(controls.contains("header_menu_position(bounds, size, window.viewport_size())"));
    assert!(menus.contains("HeaderMenu::Date => a.date_entries("));
    assert!(!menus.contains("get_visible("));
}
