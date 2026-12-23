    use super::{
        SIDEBAR_ICON_HIT, SIDEBAR_ICON_HIT_INSET, SIDEBAR_ICON_SLOT, SIDEBAR_ROW_GAP,
        SIDEBAR_ROW_PAD, bottom_bar_library_width, should_open_trash_nav_menu,
    };

    #[::core::prelude::v1::test]
    fn empty_trash_never_opens_a_context_shell() {
        assert!(!should_open_trash_nav_menu(0));
        assert!(should_open_trash_nav_menu(2));
    }

    fn text_left(indent: f32) -> f32 {
        SIDEBAR_ROW_PAD + indent + SIDEBAR_ICON_SLOT + SIDEBAR_ROW_GAP
    }

    #[::core::prelude::v1::test]
    fn top_level_rows_share_one_text_axis() {
        // 系统导航 / 顶级文件夹 / 标签：图标槽 16 + 间距 8 + 左内边距 10 = 34。
        assert_eq!(text_left(0.0), 34.0);
        assert_eq!(SIDEBAR_ICON_SLOT, 16.0);
        assert_eq!(SIDEBAR_ROW_GAP, 8.0);
    }

    #[::core::prelude::v1::test]
    fn nested_folders_indent_by_fourteen() {
        assert_eq!(text_left(14.0), 48.0);
        assert_eq!(text_left(28.0), 62.0);
        assert!(text_left(14.0) > text_left(0.0));
    }

    #[::core::prelude::v1::test]
    fn bottom_bar_library_width_keeps_actions_inside_sidebar() {
        // 220px 侧栏：内边距 20 + 栏内间距 4 + 右侧两枚 28px 按钮与 2px 间距。
        assert_eq!(bottom_bar_library_width(220.0, 0), 138.0);
        // 更新圆徽可见时多占一枚 28px 热区 + 2px 间距：220 侧栏仍留 108px 给库按钮。
        assert_eq!(bottom_bar_library_width(220.0, 1), 108.0);
        // 最窄 180px 侧栏仍有 98px 给库按钮，右侧按钮不会被挤出。
        assert_eq!(bottom_bar_library_width(180.0, 0), 98.0);
        assert_eq!(bottom_bar_library_width(180.0, 1), 68.0);
        // 极窄时下限为 0，不产生负宽度。
        assert_eq!(bottom_bar_library_width(40.0, 0), 0.0);
        assert_eq!(bottom_bar_library_width(40.0, 1), 0.0);
    }

    #[::core::prelude::v1::test]
    fn local_switcher_anchors_to_button_and_falls_back_when_collapsed() {
        use crate::overlay_pos::Rect;
        use crate::ui::onboarding::local_switcher_placement;
        let (l, b, mh) = local_switcher_placement(
            Some(Rect::new(20.0, 740.0, 140.0, 30.0)),
            372.0,
            500.0,
            1280.0,
            800.0,
        );
        assert_eq!((l, b, mh), (20.0, 68.0, 500.0));
        // 靠右越界自动回拉进视口。
        let (l_clamp, _, _) = local_switcher_placement(
            Some(Rect::new(1000.0, 740.0, 140.0, 30.0)),
            372.0,
            500.0,
            1280.0,
            800.0,
        );
        assert_eq!(l_clamp, 900.0);
        // 侧栏折叠或无可见锚点：回退左下安全区。
        assert_eq!(
            local_switcher_placement(None, 372.0, 500.0, 1280.0, 800.0),
            (12.0, 16.0, 500.0)
        );
    }

    #[::core::prelude::v1::test]
    fn folder_and_tag_icon_slots_widen_hit_area_without_moving_text_axis() {
        // 命中区扩到 22×22，但视觉仍占 16px 轴线：负边距抵消，文字左缘不变。
        assert_eq!(SIDEBAR_ICON_HIT, 22.0);
        assert_eq!(SIDEBAR_ICON_HIT_INSET, 3.0);
        assert_eq!(SIDEBAR_ICON_HIT - 2.0 * SIDEBAR_ICON_HIT_INSET, SIDEBAR_ICON_SLOT);
        assert_eq!(text_left(0.0), 34.0);
        // 原左键入口保留：两处图标槽均左键打开原图标浮层并带 250ms 轻提示。
        let src = include_str!("../../src/ui/sidebar/icon_picker.rs");
        assert_eq!(src.matches("this.open_icon_picker(").count(), 2);
        assert!(src.contains("IconPickerTarget::Folder("));
        assert!(src.contains("IconPickerTarget::Tag("));
        assert!(src.contains("SIDEBAR_ICON_HIT"));
        assert!(src.contains("crate::hover_intent::ICON_DWELL"));
        assert!(src.contains("crate::i18n::t(\"更改图标\")"));
        assert!(src.contains("with_icon_tip("));
        assert!(src.contains("alpha_mul(p.accent_soft, hover)"));
        assert!(src.contains("alpha_mul(p.accent, hover * 0.38)"));
    }
