//! iCloud 照片详情顶栏纯规约：容器断点收纳、工具落位唯一性与菜单按键裁决。

use crate::app::key_scope::{
    HistoryOp, HistoryRoute, KeyScope, OverlayKind, ScopeInputs, history_route,
};
use crate::keymap::KeyMods;
use crate::ui::detail_view::{
    DetailMenuKeyAction, ICLOUD_DETAIL_BAR_H, ICLOUD_DETAIL_COMPACT_BREAKPOINT,
    ICLOUD_DETAIL_HIDE_TITLE_BREAKPOINT, ICLOUD_DETAIL_PAD_X, ICLOUD_DETAIL_PAD_X_COMPACT,
    ICLOUD_DETAIL_RATIO_W, ICLOUD_DETAIL_RATIO_W_COMPACT, ICLOUD_DETAIL_TOOLS_BREAKPOINT,
    IcloudDetailTool, detail_menu_key_action, detail_toolbar_pads, detail_toolbar_pads_with,
    detail_trigger_opens_menu, icloud_detail_tool_placement, icloud_zoom_controls_state,
    plan_icloud_detail_header,
};

fn plain() -> KeyMods {
    KeyMods {
        control: false,
        platform: false,
        alt: false,
        shift: false,
    }
}

#[test]
fn header_breakpoints_match_container_query_plan() {
    // 宽窗：三组全展开，16px 留白、12px 左侧间距、70px 倍率钮。
    let wide = plan_icloud_detail_header(1200.0);
    assert_eq!(wide.pad_x, ICLOUD_DETAIL_PAD_X);
    assert!(!wide.collapse_tools && !wide.hide_count && !wide.hide_title);
    assert_eq!(wide.gap, 6.0);
    assert_eq!(wide.left_gap, 12.0);
    assert_eq!(wide.title_gap, 8.0);
    assert_eq!(wide.ratio_w, ICLOUD_DETAIL_RATIO_W);

    // 600：工具组收进「更多」，标题/计数/倍率仍完整。
    let tools_edge = plan_icloud_detail_header(ICLOUD_DETAIL_TOOLS_BREAKPOINT);
    assert!(tools_edge.collapse_tools);
    assert!(!tools_edge.hide_count && !tools_edge.hide_title);
    assert_eq!(tools_edge.left_gap, 6.0);
    assert_eq!(tools_edge.pad_x, ICLOUD_DETAIL_PAD_X);
    let just_wide = plan_icloud_detail_header(ICLOUD_DETAIL_TOOLS_BREAKPOINT + 0.5);
    assert!(!just_wide.collapse_tools && !just_wide.hide_count);

    // 430：计数收起、留白 10px、倍率钮 58px。
    let compact = plan_icloud_detail_header(ICLOUD_DETAIL_COMPACT_BREAKPOINT);
    assert!(compact.collapse_tools && compact.hide_count && !compact.hide_title);
    assert_eq!(compact.pad_x, ICLOUD_DETAIL_PAD_X_COMPACT);
    assert_eq!(compact.ratio_w, ICLOUD_DETAIL_RATIO_W_COMPACT);
    assert_eq!(compact.left_gap, 6.0);
    assert_eq!(compact.gap, 6.0);
    let over_compact = plan_icloud_detail_header(ICLOUD_DETAIL_COMPACT_BREAKPOINT + 0.5);
    assert!(!over_compact.hide_count);
    assert_eq!(over_compact.ratio_w, ICLOUD_DETAIL_RATIO_W);

    // 340：标题隐藏，只留返回；间距收至 4。
    let tiny = plan_icloud_detail_header(ICLOUD_DETAIL_HIDE_TITLE_BREAKPOINT);
    assert!(tiny.collapse_tools && tiny.hide_count && tiny.hide_title);
    assert_eq!(tiny.gap, 4.0);
    assert_eq!(tiny.left_gap, 0.0);
    let over_tiny = plan_icloud_detail_header(ICLOUD_DETAIL_HIDE_TITLE_BREAKPOINT + 0.5);
    assert!(!over_tiny.hide_title);
    assert_eq!(over_tiny.left_gap, 6.0);
    assert_eq!(over_tiny.gap, 6.0);
}

#[test]
fn every_tool_is_reachable_exactly_once_in_wide_and_narrow_layouts() {
    for has_live in [false, true] {
        for has_reveal in [false, true] {
            let mut expected = vec![IcloudDetailTool::Compare, IcloudDetailTool::Info];
            if has_live {
                expected.insert(0, IcloudDetailTool::Live);
            }
            if has_reveal {
                expected.insert(expected.len() - 1, IcloudDetailTool::Reveal);
            }
            for collapse in [false, true] {
                let (inline, more) =
                    icloud_detail_tool_placement(collapse, has_live, has_reveal);
                assert!(inline.contains(&IcloudDetailTool::Info), "信息栏必须始终可见");
                assert!(!more.contains(&IcloudDetailTool::Info));
                let mut all = inline.clone();
                all.extend(more.iter().copied());
                assert_eq!(all.len(), expected.len(), "不允许重复入口");
                for tool in &expected {
                    assert_eq!(all.iter().filter(|t| *t == tool).count(), 1, "{tool:?}");
                }
                if collapse {
                    assert_eq!(inline, vec![IcloudDetailTool::Info]);
                    assert!(!more.contains(&IcloudDetailTool::Info));
                    assert!(more.contains(&IcloudDetailTool::Compare));
                } else {
                    assert!(more.is_empty(), "宽窗不应多出「更多」菜单");
                    assert!(!inline.contains(&IcloudDetailTool::Live) || has_live);
                    assert!(inline.contains(&IcloudDetailTool::Compare));
                }
            }
        }
    }
}

#[test]
fn detail_header_bar_height_and_safe_pads_stay_consistent() {
    assert_eq!(ICLOUD_DETAIL_BAR_H, 52.0);
    // 常规详情顶栏默认留白保持 14；iCloud 顶栏可传 16/10 且仍避让 macOS 红绿灯与 Windows 窗口控制。
    assert_eq!(detail_toolbar_pads(false, false, 0.0, false), (14.0, 14.0));
    assert_eq!(
        detail_toolbar_pads_with(true, false, 0.0, true, 16.0),
        (crate::MAC_TRAFFIC_LIGHT_SAFE_W, 16.0)
    );
    assert_eq!(
        detail_toolbar_pads_with(false, true, 0.0, false, 10.0),
        (10.0, crate::WINDOW_CONTROLS_W)
    );
    assert_eq!(
        detail_toolbar_pads_with(false, true, 224.0, true, 10.0),
        (10.0, 10.0)
    );
}

#[test]
fn menu_keys_close_only_top_layer_and_preserve_zoom_shortcuts() {
    assert_eq!(
        detail_menu_key_action("escape", plain(), false, false, false),
        DetailMenuKeyAction::CloseMenu
    );
    assert_eq!(
        detail_menu_key_action("escape", plain(), true, false, false),
        DetailMenuKeyAction::Swallow
    );
    assert_eq!(
        detail_menu_key_action("tab", plain(), false, false, false),
        DetailMenuKeyAction::NextRow
    );
    assert_eq!(
        detail_menu_key_action(
            "tab",
            KeyMods {
                shift: true,
                ..plain()
            },
            false,
            false,
            false
        ),
        DetailMenuKeyAction::PrevRow
    );
    assert_eq!(
        detail_menu_key_action("down", plain(), false, false, false),
        DetailMenuKeyAction::NextRow
    );
    assert_eq!(
        detail_menu_key_action("up", plain(), false, false, false),
        DetailMenuKeyAction::PrevRow
    );
    assert_eq!(
        detail_menu_key_action("enter", plain(), false, false, false),
        DetailMenuKeyAction::Activate
    );
    assert_eq!(
        detail_menu_key_action("space", plain(), true, false, false),
        DetailMenuKeyAction::Swallow
    );
    // 0 / 1（按当前改键命中时）关闭菜单后交回预览缩放；未命中或组字态一律吞掉。
    assert_eq!(
        detail_menu_key_action("0", plain(), false, false, true),
        DetailMenuKeyAction::PassThroughShortcut
    );
    assert_eq!(
        detail_menu_key_action("z", plain(), false, false, false),
        DetailMenuKeyAction::Swallow
    );
    assert_eq!(
        detail_menu_key_action("escape", plain(), false, true, false),
        DetailMenuKeyAction::Swallow
    );
    assert!(detail_trigger_opens_menu("enter", plain(), false, false));
    assert!(detail_trigger_opens_menu("space", plain(), false, false));
    assert!(!detail_trigger_opens_menu("space", plain(), true, false));
    assert!(!detail_trigger_opens_menu(
        "space",
        KeyMods {
            platform: true,
            ..plain()
        },
        false,
        false
    ));
}

#[test]
fn zoom_step_buttons_follow_real_viewer_fit_and_max_limits() {
    // 适应态（含小图 1:1 适应）：减禁用、加可用。
    assert_eq!(icloud_zoom_controls_state(true, 1.0, 8.0), (false, true));
    assert_eq!(icloud_zoom_controls_state(true, 0.4, 8.0), (false, true));
    // 手动放大后：减可用；未到上限时加仍可用。
    assert_eq!(icloud_zoom_controls_state(false, 1.0, 8.0), (true, true));
    // 顶到查看器上限：加禁用，避免“可点但无变化”。
    assert_eq!(icloud_zoom_controls_state(false, 8.0, 8.0), (true, false));
    assert_eq!(icloud_zoom_controls_state(false, 7.9999, 8.0), (true, false));
    assert_eq!(icloud_zoom_controls_state(false, f32::NAN, 8.0), (true, false));
}

#[test]
fn open_detail_header_menu_is_a_top_overlay_scope() {
    let inputs = ScopeInputs {
        preview_overlay: true,
        detail_header_menu_open: true,
        ..Default::default()
    };
    assert_eq!(inputs.resolve(), KeyScope::Overlay(OverlayKind::Menu));
    // 关闭菜单后回到预览作用域，Esc 才允许关闭详情。
    let preview = ScopeInputs {
        preview_overlay: true,
        ..Default::default()
    };
    assert_eq!(preview.resolve(), KeyScope::Preview);
    // 更高层模态仍压过菜单。
    let dialog = ScopeInputs {
        preview_overlay: true,
        detail_header_menu_open: true,
        dialog_open: true,
        ..Default::default()
    };
    assert_eq!(dialog.resolve(), KeyScope::Blocked(crate::app::key_scope::BlockKind::Dialog));
    // 无焦点时菜单作用域也吞掉撤回/重做，绝不落回后台图库历史或预览操作。
    let scope = inputs.resolve();
    assert_eq!(history_route(scope, HistoryOp::Undo), HistoryRoute::Consume);
    assert_eq!(history_route(scope, HistoryOp::Redo), HistoryRoute::Consume);
    let overrides = std::collections::BTreeMap::new();
    for key in ["z", "v", "backspace", "delete", "space", "down", "enter"] {
        for mods in [
            KeyMods::default(),
            KeyMods {
                platform: true,
                ..plain()
            },
            KeyMods {
                control: true,
                ..plain()
            },
        ] {
            assert!(
                crate::app::key_scope::matched_command_in(
                    scope,
                    key,
                    mods,
                    true,
                    &overrides
                )
                .is_none(),
                "{key} 在详情顶栏菜单打开时不得命中后台命令"
            );
        }
    }
}
