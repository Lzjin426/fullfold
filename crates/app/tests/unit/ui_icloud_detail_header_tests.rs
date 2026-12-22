//! iCloud 照片看图顶栏源码守卫：共享原语、无重复「适应」、无私有样式与平台泄漏。

use crate::ui::detail_view::{
    ICLOUD_DETAIL_BAR_H, ICLOUD_DETAIL_MENU_W, ICLOUD_DETAIL_TITLE_FONT,
};

fn header_src() -> String {
    format!(
        "{}\n{}",
        include_str!("../../src/ui/detail_view/icloud_header.rs"),
        include_str!("../../src/ui/detail_view/icloud_header_menu.rs")
    )
}

fn detail_src() -> &'static str {
    include_str!("../../src/ui/detail_view.rs")
}

#[test]
fn header_reuses_shared_pill_primitives_and_has_no_private_visuals() {
    let src = header_src();
    for needle in [
        "pill_group_with_bg(&p, p.canvas)",
        "pill_single_group_with_bg(&p, p.canvas)",
        "pill_icon_btn_shell(",
        "pill_single_icon_btn_shell(",
        "pill_button_bg(",
        "pill_icon_fg(",
    ] {
        assert!(src.contains(needle), "应复用共享胶囊原语：{needle}");
    }
    assert!(src.contains("metrics::TOOLBAR_PILL_BTN_W"));
    assert!(src.contains("metrics::TOOLBAR_PILL_BTN_H"));
    assert!(src.contains("metrics::ICON_TOOLBAR"));
    assert!(src.contains("metrics::TEXT_CAPTION"));
    assert!(src.contains("crate::palette::RADIUS_PILL"));
    assert!(src.contains("window_center_global(window)"));
    assert!(src.contains("open_compare_window_for_preview_source("));
    assert!(src.contains("reveal_preview_target("));
    assert!(src.contains("toggle_inspector()"));
    assert!(src.contains("overlay_reset_fit()"));
    assert!(src.contains("overlay_set_actual()"));
    assert!(src.contains("click_apple_live("));
    assert!(src.contains("close_preview()"));
    assert!(src.contains("grid_focus.focus(window, cx)"));

    // 禁止业务页私有颜色 / 私有阴影 / 手写描边 / 平台分支 / 裸进程调用。
    for banned in [
        "0x",
        "BoxShadow {",
        ".border_1().border_color(",
        "target_os",
        "cfg!(windows)",
        "Command::new",
        "hsla(",
        "rgb(",
        "with_alpha(",
    ] {
        assert!(!src.contains(banned), "顶栏不得含私有样式或平台泄漏：{banned}");
    }
    // 禁止 0×20 假锚点与自造气泡。
    assert!(!src.contains("Rect::new(0"));
    assert!(!src.contains("Size::new"));
    assert!(!src.contains("TipAnchor"));
}

#[test]
fn header_has_no_duplicate_fit_control_and_drives_zoom_from_viewer_state() {
    let src = header_src();
    let detail = detail_src();
    // 顶栏不再渲染底部深色缩放胶囊，也不手写「适应 / 1:1」文字按钮。
    assert!(!src.contains("image_zoom_controls"));
    assert!(!src.contains("\"适应\""));
    assert!(!src.contains("\"1:1\""));
    assert!(!src.contains("overlay_is_actual"));
    assert_eq!(src.matches("overlay_zoom_text()").count(), 1);
    assert!(src.matches("overlay_is_fit()").count() >= 1);
    assert!(src.contains("icloud_zoom_controls_state("));
    // 倍率下拉的唯一两个动作：适应窗口 / 原始像素 1:1。
    assert_eq!(src.matches("\"适应窗口\"").count(), 1);
    assert_eq!(src.matches("\"原始像素 1:1\"").count(), 1);
    assert!(src.contains("gallery.fit"));
    assert!(src.contains("gallery.actual"));
    assert!(src.contains("menu_text_item("));
    // iCloud 分支在详情里提前返回，不再落到底部倍率胶囊与右上悬浮圆钮。
    let branch = detail
        .split_once("if icloud_header {")
        .expect("详情应分流 iCloud 顶栏")
        .1
        .split_once("let caps = crate::platform::caps();")
        .expect("iCloud 分支应以提前 return 收口")
        .0;
    assert!(branch.contains("render_icloud_detail_header"));
    assert!(branch.contains("render_icloud_header_dismiss_layer"));
    assert!(!branch.contains("image_zoom_controls"));
    assert!(!branch.contains("floating_controls"));
    assert!(!branch.contains("detail:close"));
    // 其余来源（主图库 / 其它外部库）仍保留 3A 统一详情布局。
    assert!(detail.contains("(!is_video).then("));
    assert!(detail.contains("self.image_zoom_controls(index, total, false, cx)"));
}

#[test]
fn header_narrow_rules_collapse_tools_ellipsize_title_and_never_wrap() {
    let src = header_src();
    assert!(src.contains("plan_icloud_detail_header("));
    assert!(src.contains("icloud_detail_tool_placement("));
    assert!(src.contains("layout.hide_title"));
    assert!(src.contains("layout.hide_count"));
    assert!(src.contains("layout.collapse_tools"));
    assert!(src.contains("whitespace_nowrap()"));
    assert!(src.contains("overflow_hidden()"));
    assert!(src.contains("text_ellipsis()"));
    // 「更多」按钮只在窄窗收纳工具时渲染（更多菜单非空才有 more_slot）。
    assert!(src.contains("if !more_tools.is_empty() {"));
    assert!(src.contains("\"detail:more\""));
    // 信息栏入口始终保留在右侧工具组。
    assert!(src.contains("\"detail:inspector\""));
    assert!(src.contains("IcloudDetailTool::Info"));
    assert_eq!(ICLOUD_DETAIL_TITLE_FONT, 13.5);
    assert_eq!(ICLOUD_DETAIL_BAR_H, 52.0);
    assert_eq!(ICLOUD_DETAIL_MENU_W, 182.0);
}

#[test]
fn header_menus_anchor_to_trigger_rect_and_return_focus_on_escape_and_outside_click() {
    let src = header_src();
    let menu = include_str!("../../src/ui/menu.rs");
    assert!(menu.contains("pub(crate) fn anchored_menu("));
    assert!(menu.contains("pub(crate) fn button_menu_position("));
    assert!(menu.contains("crate::overlay_pos::place("));
    assert!(src.contains("crate::ui::menu::anchored_menu(panel)"));
    assert!(src.contains("capture_key_down("));
    assert!(src.contains("trigger.focus(window, cx)"));
    assert!(src.contains("first_row.focus(window, cx)"));
    assert!(src.contains("detail_menu_key_action("));
    assert!(src.contains("icloud_zoom_controls_state("));
    // 外点遮罩只覆盖内容区（顶栏高度以下），不重复全屏遮罩。
    let dismiss = src
        .split_once("fn render_icloud_header_dismiss_layer")
        .expect("缺少外点遮罩")
        .1;
    assert!(dismiss.contains(".top(px(ICLOUD_DETAIL_BAR_H))"));
    assert!(!dismiss.contains(".inset_0()"));
    // 菜单状态纳入顶层浮层作用域，并随切图/关详情清空。
    let scope = include_str!("../../src/app/key_scope.rs");
    assert!(scope.contains("detail_header_menu_open"));
    assert!(scope.contains("return KeyScope::Overlay(Menu);"));
    let models = include_str!("../../src/state/models.rs");
    assert!(models.contains("pub detail_header_menu: Option<DetailHeaderMenu>"));
    let nav = include_str!("../../src/app/preview_navigation.rs");
    assert!(nav.contains("ov.detail_header_menu = None;"));
    let render = include_str!("../../src/app/window_render.rs");
    assert!(render.contains("this.close_detail_header_menu();"));
    assert!(render.contains("detail_header_menu_focus"));
    let keys = include_str!("../../src/app/preview_keyboard.rs");
    assert!(keys.contains("detail_header_menu_focus"));
    assert!(keys.contains("self.close_detail_header_menu();"));
}

#[test]
fn header_live_states_and_new_labels_are_internationalized() {
    let src = header_src();
    assert!(src.contains("live_action_label(&phase)"));
    assert!(src.contains("AppleLivePhase::Playing"));
    assert!(src.contains("AppleLivePhase::Preparing"));
    for key in [
        "返回照片库",
        "更多操作",
        "选择缩放比例",
        "原始像素 1:1",
        "适应窗口",
        "缩小",
        "放大",
        "信息栏",
        "在独立对照窗中打开",
        "在文件夹中显示",
    ] {
        assert!(
            crate::i18n::has_key(key),
            "iCloud 顶栏文案缺少英文词典：{key}"
        );
    }
}

#[test]
fn dropdown_anchors_to_measured_trigger_rect_and_clamps_inside_viewport() {
    use crate::overlay_pos::Side;
    use crate::ui::menu::button_menu_position;
    use gpui_kit::{Bounds, point, px, size};

    let viewport = size(px(1280.), px(800.));
    let panel = size(px(182.), px(74.));
    // 倍率钮在栏内：菜单贴在触发钮正下方并按触发钮中心居中。
    let trigger = Bounds::new(point(px(900.), px(9.)), size(px(70.), px(28.)));
    let placed = button_menu_position(trigger, panel, viewport);
    assert_eq!(placed.side, Side::Bottom);
    assert_eq!(placed.y, 9.0 + 28.0 + crate::overlay_pos::TRIGGER_GAP);
    assert!((placed.x + 91.0 - (900.0 + 35.0)).abs() <= 0.01);

    // 「更多」贴近右侧时自动回拉进安全区，不越出窗口。
    let edge = Bounds::new(point(px(1262.), px(9.)), size(px(30.), px(28.)));
    let clamped = button_menu_position(edge, panel, viewport);
    assert!(clamped.x >= crate::overlay_pos::SAFE_MARGIN - 0.01);
    assert!(
        clamped.x + 182.0
            <= 1280.0 - crate::overlay_pos::SAFE_MARGIN + 0.01
    );
}
