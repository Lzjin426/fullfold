//! 统一导出弹窗的模态按键拦截与目标切换单测。

use crate::ui::quiet_modal::{
    dialog_key_input_focused, esc_action_full, should_swallow_key, EscAction, ExportTarget,
};
use super::fields::{FORM_KEY_FONT, FORM_KEY_W};
use crate::i18n::{translate_for, Lang};
use crate::ui::menu::est_text_width;

#[::core::prelude::v1::test]
fn export_form_row_labels_fit_key_column_in_both_languages() {
    for key in ["目标仓库", "存放目录"] {
        for lang in [Lang::ZhCn, Lang::En] {
            let label = translate_for(lang, key);
            let width = est_text_width(label, FORM_KEY_FONT);
            assert!(
                width <= FORM_KEY_W,
                "export form label {label:?} ({lang:?}) estimated width {width:.1}px exceeds key column {FORM_KEY_W}px"
            );
        }
    }
    assert_eq!(translate_for(Lang::En, "目标仓库"), "Vault");
    assert_eq!(translate_for(Lang::En, "存放目录"), "Folder");
}

#[::core::prelude::v1::test]
fn new_folder_inputs_count_as_focused_in_both_modes() {
    for (quiet_nf, obsidian_nf, label) in [
        (true, false, "quiet"),
        (false, true, "obsidian"),
    ] {
        let focused =
            dialog_key_input_focused(false, false, false, quiet_nf, obsidian_nf);
        assert!(focused, "{label} 新建子文件夹输入框必须视为聚焦");
        for key in ["delete", "backspace", "space"] {
            assert!(
                !should_swallow_key(key, focused),
                "{label} 模式下 {key} 不能吞掉，否则输入框无法删字/打空格"
            );
        }
    }
    let unfocused = dialog_key_input_focused(false, false, false, false, false);
    assert!(!unfocused);
    for key in ["delete", "backspace", "space"] {
        assert!(should_swallow_key(key, unfocused), "{key}");
    }
    // 标题/搜索框聚焦仍按聚焦处理。
    assert!(dialog_key_input_focused(true, false, false, false, false));
    assert!(dialog_key_input_focused(false, true, false, false, false));
    assert!(dialog_key_input_focused(false, false, true, false, false));
}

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
