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
    assert_eq!(ExportTarget::from_str("pdf"), Some(ExportTarget::Pdf));
    assert_eq!(ExportTarget::from_str("a4"), Some(ExportTarget::Pdf));
    assert_eq!(ExportTarget::from_str("other"), None);
    assert_eq!(ExportTarget::Obsidian.as_str(), "obsidian");
    assert_eq!(ExportTarget::Folder.as_str(), "folder");
    assert_eq!(ExportTarget::Pdf.as_str(), "pdf");
    assert_eq!(ExportTarget::Quiet.step(1), ExportTarget::Obsidian);
    assert_eq!(ExportTarget::Obsidian.step(1), ExportTarget::Folder);
    assert_eq!(ExportTarget::Folder.step(1), ExportTarget::Pdf);
    assert_eq!(ExportTarget::Pdf.step(1), ExportTarget::Quiet);
    assert_eq!(ExportTarget::Quiet.step(-1), ExportTarget::Pdf);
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
    assert!(!connector_missing(ExportTarget::Pdf, false, false));
}

// ---- 菜单项关闭后开弹窗/浮层：焦点兜底回归（缺陷 D） ----

fn source_between<'a>(src: &'a str, start: &str, end: &str, label: &str) -> &'a str {
    let (_, rest) = src
        .split_once(start)
        .unwrap_or_else(|| panic!("缺少源码标记起始：{label} -> {start}"));
    let (body, _) = rest
        .split_once(end)
        .unwrap_or_else(|| panic!("缺少源码标记结束：{label} -> {end}"));
    body
}

#[::core::prelude::v1::test]
fn menu_click_export_dialog_hands_root_focus_back_before_dialog_renders() {
    // 根因：menu_item 行可聚焦，点击「导出…」后 close_popup 移除该行，焦点悬空。
    let menu = include_str!("../../src/ui/menu.rs");
    let base = source_between(
        menu,
        "fn menu_item_base_indented",
        "fn menu_section",
        "menu_item_base_indented",
    );
    assert!(base.contains(".focusable()") && base.contains(".tab_index(0)"));

    let controller = include_str!("../../src/ui/quiet_modal/controller.rs");
    let open_export = source_between(
        controller,
        "pub fn open_export_dialog",
        "/// 在 Quiet 中打开已关联文档。",
        "open_export_dialog",
    );
    let dismiss = open_export
        .find("self.dismiss_transient_overlays();")
        .expect("open_export_dialog 先收起瞬时浮层");
    let focus = open_export
        .find("self.grid_focus.focus(window, cx);")
        .expect("open_export_dialog 必须把焦点交还根层，保证 Esc/Enter/Tab 立即生效");
    assert!(
        focus > dismiss,
        "根层焦点须在 dismiss_transient_overlays 之后补设"
    );

    let reader_more = include_str!("../../src/ui/content/reader_more.rs");
    let export_click = reader_more
        .split_once("let key = \"pop:reader:export\";")
        .expect("reader more export entry")
        .1
        .split_once("for entry in reader_more_entries")
        .expect("reader more export end")
        .0;
    assert!(export_click.contains("this.close_popup();"));
    assert!(export_click.contains("this.open_export_dialog(vec![id], target, window, cx);"));
}

#[::core::prelude::v1::test]
fn popup_close_arms_deferred_root_focus_restore_without_stealing_new_focus() {
    let nav = include_str!("../../src/state/nav_filter.rs");
    assert!(nav.contains("pub(crate) popup_focus_restore: bool"));
    assert!(nav.contains("self.popup_focus_restore = false;"));
    assert!(include_str!("../../src/app/startup.rs").contains("popup_focus_restore: false"));

    let reader_nav = include_str!("../../src/app/reader_navigation.rs");
    let close_popup = source_between(
        reader_nav,
        "pub fn close_popup(&mut self)",
        "pub(crate) fn consume_popup_focus_restore",
        "close_popup",
    );
    assert!(close_popup.contains("if self.navigation.popup.is_some()"));
    assert!(close_popup.contains("self.navigation.popup_focus_restore = true;"));
    let consume = source_between(
        reader_nav,
        "pub(crate) fn consume_popup_focus_restore",
        "pub fn nav_name",
        "consume_popup_focus_restore",
    );
    // 只有焦点真正悬空（原菜单项已随渲染树移除）才补还根层；新输入框/弹窗已有焦点时不抢占。
    assert!(consume.contains("window.focused(cx).is_none()"));
    assert!(consume.contains("self.grid_focus.focus(window, cx);"));
    assert!(consume.contains("self.navigation.popup.is_none()"));
    assert!(include_str!("../../src/app/window_render.rs")
        .contains("self.consume_popup_focus_restore(window, cx);"));
    assert!(include_str!("../../src/ui/reader_popout/window.rs")
        .contains("self.consume_popup_focus_restore(window, cx);"));
}

#[::core::prelude::v1::test]
fn all_menu_opened_modals_and_pickers_focus_fallback_root() {
    let cases = [
        (
            "Quiet 版本历史",
            include_str!("../../src/ui/quiet_versions_modal.rs"),
            "pub fn open_quiet_versions",
            "pub fn close_quiet_versions",
        ),
        (
            "Quiet 仓库选择器",
            include_str!("../../src/ui/quiet_repo_picker.rs"),
            "pub fn open_quiet_repo_picker",
            "pub fn close_quiet_repo_picker",
        ),
        (
            "Obsidian 仓库选择器",
            include_str!("../../src/ui/obsidian_picker.rs"),
            "pub fn open_obsidian_picker",
            "pub fn close_obsidian_picker",
        ),
        (
            "外部文件夹挂载弹窗",
            include_str!("../../src/ui/quiet_modal/external_mount.rs"),
            "pub fn open_external_mount_dialog",
            "pub fn close_external_mount_dialog",
        ),
        (
            "标签/文件夹选择器",
            include_str!("../../src/app/library.rs"),
            "pub(crate) fn open_picker_for_selection",
            "pub(crate) fn current_library_has_tokens",
        ),
    ];
    for (label, src, start, end) in cases {
        let body = source_between(src, start, end, label);
        assert!(
            body.contains("self.grid_focus.focus(window, cx);"),
            "{label} 从菜单项打开后必须交还根层焦点"
        );
    }
    // 阅读器「更多」菜单进入版本历史/归入文件夹同走显式 window 焦点归还入口。
    let reader_more = include_str!("../../src/ui/content/reader_more.rs");
    assert!(reader_more.contains("this.open_quiet_versions(id.clone(), window, cx);"));
    assert!(reader_more.contains("this.open_picker_for_selection(false, window, cx);"));

    // 右键菜单 → 无输入导出浮层同属一类：仅带输入框的 Tags 浮层保留自持焦点。
    let window_render = include_str!("../../src/app/window_render.rs");
    assert!(window_render
        .contains("Some(crate::ui::inspector::popovers::InspectorPopover::Tags { .. })"));
    assert!(!window_render.contains("|| self.navigation.inspector_popover.is_some()"));
    // 独立窗顶栏置顶键关闭共享菜单后走浮层关闭还焦路径；顶栏按钮已并入共享阅读顶栏。
    let popout = include_str!("../../src/ui/reader_popout/window.rs");
    let pin = source_between(
        popout,
        "fn popout_pin_button",
        "pub(crate) fn popout_close_button",
        "独立窗置顶键",
    );
    assert!(pin.contains("this.close_popup();"));
    assert!(pin.contains("this.toggle_popout_pin(window, cx);"));
    assert!(popout.contains("self.consume_popup_focus_restore(window, cx);"));
    // 独立窗共享「更多」菜单里的定位 / 快照 / 原网页入口仍显式还根层焦点，
    // 否则菜单项卸载后窗口内 Esc 与快捷键会失灵。
    let locate = source_between(
        reader_more,
        "let key = \"pop:popout:locate\";",
        "if snapshot.is_some() {",
        "独立窗定位菜单",
    );
    assert!(locate.contains("this.popout_locate_in_main(false, cx);"));
    assert!(locate.contains("this.grid_focus.focus(window, cx);"));
    let snapshot = source_between(
        reader_more,
        "let key = \"pop:popout:snapshot\";",
        "if let Some(url) = origin_url.clone() {",
        "独立窗快照菜单",
    );
    assert!(snapshot.contains("this.popout_locate_in_main(true, cx);"));
    assert!(snapshot.contains("this.grid_focus.focus(window, cx);"));
    let origin = source_between(
        reader_more,
        "ReaderMoreEntry::OpenOrigin => {",
        "ReaderMoreEntry::Snapshot => {",
        "独立窗原网页菜单",
    );
    assert!(origin.contains("if popout {"));
    assert!(origin.contains("this.popout_open_original(cx);"));
    assert!(origin.contains("this.grid_focus.focus(window, cx);"));
}
