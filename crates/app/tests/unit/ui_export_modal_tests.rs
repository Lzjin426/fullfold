//! 统一导出弹窗的模态按键拦截与目标切换单测。

use super::fields::{FORM_KEY_FONT, FORM_KEY_W};
use crate::i18n::{Lang, translate_for};
use crate::ui::menu::est_text_width;
use crate::ui::quiet_modal::{
    EscAction, ExportTarget, NewFolderEntryAction, connector_missing, dialog_key_input_focused,
    esc_action_full, new_folder_entry_action, should_swallow_key,
};

#[::core::prelude::v1::test]
fn export_form_row_labels_fit_key_column_in_both_languages() {
    for key in ["目标仓库", "存放目录", "导出格式"] {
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
    assert_eq!(translate_for(Lang::En, "导出格式"), "Format");
}

#[::core::prelude::v1::test]
fn new_folder_inputs_count_as_focused_in_both_modes() {
    for (quiet_nf, obsidian_nf, label) in [(true, false, "quiet"), (false, true, "obsidian")] {
        let focused = dialog_key_input_focused(false, false, false, quiet_nf, obsidian_nf);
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
    assert_eq!(ExportTarget::from_str("folder"), Some(ExportTarget::Folder));
    assert_eq!(ExportTarget::from_str("local"), Some(ExportTarget::Folder));
    assert_eq!(ExportTarget::from_str("other"), None);
    assert_eq!(ExportTarget::Obsidian.as_str(), "obsidian");
    assert_eq!(ExportTarget::Folder.as_str(), "folder");
    assert_eq!(ExportTarget::Quiet.step(1), ExportTarget::Obsidian);
    assert_eq!(ExportTarget::Obsidian.step(1), ExportTarget::Folder);
    assert_eq!(ExportTarget::Folder.step(1), ExportTarget::Quiet);
    assert_eq!(ExportTarget::Quiet.step(-1), ExportTarget::Folder);
}

#[::core::prelude::v1::test]
fn obsidian_vault_dropdown_shows_clean_names_and_parent_only_for_duplicates() {
    use crate::ui::quiet_modal::obsidian::obsidian_vault_parent_suffix;
    use fullfold_core::external_source::ObsidianVault;
    use std::path::PathBuf;

    fn vault(name: &str, root: &str) -> ObsidianVault {
        let root = PathBuf::from(root);
        ObsidianVault {
            name: name.to_string(),
            scan_root: root.clone(),
            root,
            attachment_folder: None,
            attachment_raw: None,
            attachment_missing: false,
        }
    }

    // 不重名：绝不追加任何路径/父目录，列表只显示仓库名。
    let unique = [
        vault("AI space", "/Users/alice/Documents/AI space"),
        vault("alice_base", "/Users/alice/Work/alice_base"),
    ];
    assert_eq!(obsidian_vault_parent_suffix(&unique, &unique[0]), None);
    assert_eq!(obsidian_vault_parent_suffix(&unique, &unique[1]), None);

    // 两个及以上完全重名：仅重名项追加最后一级父目录名（不复现完整路径）。
    let dup = [
        vault("AI space", "/Users/alice/Company/AI space"),
        vault("AI space", "/Users/alice/Personal/AI space"),
        vault("alice_base", "/Users/alice/Work/alice_base"),
    ];
    assert_eq!(
        obsidian_vault_parent_suffix(&dup, &dup[0]).as_deref(),
        Some("Company")
    );
    assert_eq!(
        obsidian_vault_parent_suffix(&dup, &dup[1]).as_deref(),
        Some("Personal")
    );
    assert_eq!(obsidian_vault_parent_suffix(&dup, &dup[2]), None);
    // 尾段不能包含路径分隔符或整个路径。
    let suffix = obsidian_vault_parent_suffix(&dup, &dup[0]).unwrap();
    assert!(!suffix.contains('/') && !suffix.contains('\\'));
}

#[::core::prelude::v1::test]
fn filter_sort_segment_phase_maps_axes_across_both_spaces() {
    use crate::api::Sort;
    use crate::ui::content::filter_popup::sort_axis_phase;
    // 图库三段：时间 / 标题 / 大小。
    assert_eq!(sort_axis_phase(Sort::AddedDesc, true), 0.0);
    assert_eq!(sort_axis_phase(Sort::TitleAsc, true), 0.5);
    assert_eq!(sort_axis_phase(Sort::SizeDesc, true), 1.0);
    // 剪藏两段：大小在展示层回落时间维度。
    assert_eq!(sort_axis_phase(Sort::SizeAsc, false), 0.0);
    assert_eq!(sort_axis_phase(Sort::TitleDesc, false), 1.0);
}

#[::core::prelude::v1::test]
fn folder_tree_indents_hierarchically_and_never_flattens_slash_paths() {
    use crate::quiet_cli::QuietFolder;
    use crate::ui::quiet_modal::folder_tree::{
        FOLDER_TREE_INDENT, FOLDER_TREE_ROOT_INDENT, build_folder_tree_rows, folder_row_indent,
        obsidian_folder_tree_items, quiet_folder_tree_items, toggle_folder_node,
    };
    use std::collections::HashSet;

    // Obsidian 相对路径：按父子层级排序，每行 name 只含当前目录名；含反斜杠归一化。
    let obsidian = vec![
        "01-code & project/300KW 齿轮箱/gear-opti".to_string(),
        "01-code & project/300KW 齿轮箱".to_string(),
        "01-code & project".to_string(),
        "Zeta\\nested".to_string(),
    ];
    let items = obsidian_folder_tree_items(&obsidian);
    let mut toggled = HashSet::new();
    let rows = build_folder_tree_rows(&items, "", &toggled);
    // 顶层默认展开（01-code & project、Zeta 可见；Zeta 的一级子目录默认展开显示）。
    let names: Vec<(&str, usize)> = rows.iter().map(|r| (r.name.as_str(), r.depth)).collect();
    assert_eq!(
        names,
        vec![
            ("01-code & project", 0),
            ("300KW 齿轮箱", 1),
            ("Zeta", 0),
            ("nested", 1),
        ],
        "默认展开顶层；深层目录暂折叠，且只显示当前目录名"
    );
    assert!(rows[0].has_children && rows[0].expanded);
    assert_eq!(rows[0].parent_path, "");
    assert_eq!(rows[0].key, "01-code & project");
    // 任何展示名都不包含斜杠平摊路径。
    assert!(
        rows.iter()
            .all(|r| !r.name.contains('/') && !r.name.contains('\\'))
    );
    // 点击展开深层父目录后，叶目录按 18px/层缩进出现。
    toggle_folder_node(&mut toggled, "01-code & project");
    let rows = build_folder_tree_rows(&items, "", &toggled);
    assert!(
        rows.iter()
            .all(|r| r.name != "01-code & project" || !r.expanded)
    );
    assert!(!rows.iter().any(|r| r.name == "300KW 齿轮箱"));
    toggle_folder_node(&mut toggled, "01-code & project");
    toggle_folder_node(&mut toggled, "01-code & project/300KW 齿轮箱");
    let rows = build_folder_tree_rows(&items, "", &toggled);
    let leaf = rows
        .iter()
        .find(|r| r.name == "gear-opti")
        .expect("展开后应显示深层叶目录");
    assert_eq!(leaf.depth, 2);
    assert_eq!(leaf.parent_path, "01-code & project/300KW 齿轮箱");
    assert_eq!(FOLDER_TREE_ROOT_INDENT, 8.0);
    assert_eq!(folder_row_indent(0), 20.0);
    assert_eq!(folder_row_indent(2), 20.0 + 2.0 * FOLDER_TREE_INDENT);
    // 目录搜索是包含匹配，用户可搜到库根目录行本身。
    use crate::ui::quiet_modal::root_matches;
    assert!(root_matches("库根目录", "库根"));
    assert!(!root_matches("库根目录", "阅读"));

    // Quiet 路径带 `<lib>/` 前缀：同样树形缩进，key 保留完整选择路径。
    let quiet = vec![
        QuietFolder {
            path: "doc/01-code & project/300KW 齿轮箱".into(),
            title: "300KW 齿轮箱".into(),
            depth: 1,
        },
        QuietFolder {
            path: "doc/01-code & project".into(),
            title: "01-code & project".into(),
            depth: 0,
        },
    ];
    let qitems = quiet_folder_tree_items(&quiet, "doc");
    let qrows = build_folder_tree_rows(&qitems, "", &HashSet::new());
    assert_eq!(
        qrows
            .iter()
            .map(|r| (r.name.as_str(), r.depth, r.key.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("01-code & project", 0, "doc/01-code & project"),
            ("300KW 齿轮箱", 1, "doc/01-code & project/300KW 齿轮箱"),
        ]
    );
}

#[::core::prelude::v1::test]
fn folder_tree_search_expands_ancestor_chain_and_highlights_match() {
    use crate::ui::quiet_modal::folder_tree::{build_folder_tree_rows, obsidian_folder_tree_items};
    use std::collections::HashSet;

    let items = obsidian_folder_tree_items(&[
        "01-code & project/300KW 齿轮箱/gear-opti".into(),
        "01-code & project/300KW 齿轮箱/other".into(),
        "Notes/daily".into(),
    ]);
    // 搜索深层叶目录：祖先链全部展开显示，非命中分支不出现。
    let rows = build_folder_tree_rows(&items, "GEAR", &HashSet::new());
    let summary: Vec<(&str, usize, bool)> = rows
        .iter()
        .map(|r| (r.name.as_str(), r.depth, r.matched))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("01-code & project", 0, false),
            ("300KW 齿轮箱", 1, false),
            ("gear-opti", 2, true),
        ],
        "命中子目录时展开祖先链，并区分上下文行"
    );
    assert!(rows.iter().all(|r| r.expanded || !r.has_children));
    assert!(rows.iter().all(|r| !r.name.contains('/')));
    // 无命中返回空，供 UI 展示空态。
    assert!(build_folder_tree_rows(&items, "zzz-not-found", &HashSet::new()).is_empty());
}

#[::core::prelude::v1::test]
fn export_target_card_keeps_folder_panel_after_folder_row() {
    use crate::ui::quiet_modal::target_card_children;
    // 存放目录行永远在行内目录面板之前；收起时只有目标与目录两行。
    assert_eq!(
        target_card_children("repo", "folder", None::<&str>),
        vec!["repo", "folder"]
    );
    assert_eq!(
        target_card_children("repo", "folder", Some("panel")),
        vec!["repo", "folder", "panel"]
    );
}

#[::core::prelude::v1::test]
fn export_modal_keeps_space_on_all_sides_in_short_windows() {
    use crate::ui::quiet_modal::{export_modal_bounds, export_modal_top};
    assert_eq!(export_modal_bounds(1360., 860.), (420., 424.));
    assert_eq!(export_modal_bounds(380., 320.), (348., 288.));
    assert_eq!(export_modal_bounds(0., 0.), (0., 0.));
    assert_eq!(export_modal_top(860., 424.), 218.);
    assert_eq!(export_modal_top(320., 288.), 16.);
    assert_eq!(export_modal_top(200., 288.), 16.);
}

#[::core::prelude::v1::test]
fn new_folder_entry_toggles_inline_input_and_blocks_while_exporting() {
    // 常规态：未输入 → 开启原位新建；输入已开 → 再点取消（Quiet/Obsidian 共用同一动作）。
    assert_eq!(
        new_folder_entry_action(false, false),
        Some(NewFolderEntryAction::Start)
    );
    assert_eq!(
        new_folder_entry_action(false, true),
        Some(NewFolderEntryAction::Cancel)
    );
    // 导出中禁用「+ 新建」，不能在中途开启或取消输入。
    assert_eq!(new_folder_entry_action(true, false), None);
    assert_eq!(new_folder_entry_action(true, true), None);
}

#[::core::prelude::v1::test]
fn missing_connector_replaces_only_the_unavailable_quiet_action() {
    assert!(connector_missing(ExportTarget::Quiet, false, false));
    assert!(!connector_missing(ExportTarget::Quiet, false, true));
    assert!(!connector_missing(ExportTarget::Quiet, true, false));
    assert!(!connector_missing(ExportTarget::Obsidian, false, false));
    assert!(!connector_missing(ExportTarget::Folder, false, false));
}
