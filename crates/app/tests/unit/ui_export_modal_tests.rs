//! 统一导出弹窗的模态按键拦截与目标切换单测。

use crate::ui::quiet_modal::{esc_action_full, should_swallow_key, EscAction, ExportTarget};

#[::core::prelude::v1::test]
fn modal_swallows_delete_backspace_space_without_input_focus() {
    for key in ["delete", "backspace", "space", "enter", "escape"] {
        assert!(should_swallow_key(key, false), "{key}");
        assert!(!should_swallow_key(key, true), "{key}");
    }
    // 普通字符键不吞，输入框聚焦时一切按键交给输入框。
    assert!(!should_swallow_key("a", false));
    assert!(!should_swallow_key("a", true));
}

#[::core::prelude::v1::test]
fn escape_layers_cover_obsidian_picker_and_menus() {
    assert_eq!(
        esc_action_full(false, true, true, true, true),
        EscAction::CancelNewFolder
    );
    assert_eq!(
        esc_action_full(false, false, false, true, false),
        EscAction::CloseLibMenu
    );
    assert_eq!(
        esc_action_full(false, false, false, false, true),
        EscAction::CloseLibMenu
    );
    assert_eq!(
        esc_action_full(false, false, true, false, false),
        EscAction::CloseLibMenu
    );
    assert_eq!(
        esc_action_full(false, false, false, false, false),
        EscAction::Close
    );
    assert_eq!(
        esc_action_full(true, true, true, true, true),
        EscAction::Ignore
    );
}

#[::core::prelude::v1::test]
fn export_target_round_trips_known_names() {
    assert_eq!(ExportTarget::from_str("quiet"), Some(ExportTarget::Quiet));
    assert_eq!(
        ExportTarget::from_str(" Obsidian "),
        Some(ExportTarget::Obsidian)
    );
    assert_eq!(ExportTarget::from_str("other"), None);
    assert_eq!(ExportTarget::Obsidian.as_str(), "obsidian");
}
