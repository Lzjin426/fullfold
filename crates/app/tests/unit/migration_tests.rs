use crate::app::key_scope::{BlockKind, KeyScope, ScopeInputs};
use crate::state::migration::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn sample_scan() -> MigrationScanView {
    MigrationScanView {
        folders: vec![("旅行/日本".into(), 3)],
        media_files: 3,
        total_bytes: 300,
        estimated_files: 6,
        estimated_duplicates: 1,
        skipped_files: 0,
        skipped_deleted: 0,
        library_name: None,
        issues: Vec::new(),
        free_bytes: Some(10_000),
        required_bytes: 1_000,
        insufficient_space: false,
    }
}

fn sample_result() -> MigrationResultView {
    MigrationResultView {
        imported: 3,
        skipped_duplicates: 1,
        folders_created: 2,
        result_dir: std::path::PathBuf::from("/tmp/migration-out"),
        issues: vec![MigrationIssueView {
            name: "a/b.txt".into(),
            reason: "格式不支持".into(),
        }],
        ..Default::default()
    }
}

#[test]
fn migration_mode_defaults_and_primary_gate() {
    let mut st = MigrationState::new();
    assert_eq!(st.mode, MigrationMode::Import);
    assert_eq!(st.source, MigrationSource::Folder);
    assert!(st.preserve_folders);
    assert!(st.skip_duplicates);
    assert!(st.markdown);
    assert!(st.redact);
    assert!(!st.zip);

    st.open_modal(MigrationMode::Import, 7);
    assert!(st.open);
    assert!(!st.primary_enabled());
    st.set_source_path(Some(std::path::PathBuf::from("/tmp/src")));
    assert!(!st.primary_enabled());
    let cancel = Arc::new(AtomicBool::new(false));
    st.begin_scan(1, cancel);
    assert_eq!(st.stage, MigrationStage::Scanning);
    assert!(!st.primary_enabled());

    let mut full = sample_scan();
    full.insufficient_space = true;
    st.apply_scan(1, full);
    assert_eq!(st.stage, MigrationStage::Ready);
    assert!(!st.primary_enabled(), "磁盘空间不足必须拦截开始");

    st.apply_scan(1, sample_scan());
    assert!(st.primary_enabled());

    // 导出方向：重新打开独立导出界面，需要目标路径 + 预检结果。
    st.open_modal(MigrationMode::Export, 7);
    assert_eq!(st.stage, MigrationStage::Setup);
    assert!(!st.primary_enabled());
    st.set_dest_path(Some(std::path::PathBuf::from("/tmp/out")));
    let cancel = Arc::new(AtomicBool::new(false));
    st.begin_scan(2, cancel);
    st.apply_scan(2, sample_scan());
    assert!(st.primary_enabled());
    // 切换 Markdown 选项使既有预检作废。
    st.invalidate_scan();
    assert_eq!(st.stage, MigrationStage::Setup);
    assert!(!st.primary_enabled());
}

#[test]
fn migration_focus_trap_enter_tab_and_escape_layers() {
    let mut st = MigrationState::new();
    st.open_modal(MigrationMode::Import, 1);
    let actions = st.focus_actions();
    // 独立导入弹窗：焦点链只含导入相关项，绝无模式切换分段。
    assert_eq!(
        actions,
        vec![
            MigrationAction::SourceFolder,
            MigrationAction::SourceEagle,
            MigrationAction::PickPath,
            MigrationAction::TogglePreserveFolders,
            MigrationAction::ToggleSkipDuplicates,
            MigrationAction::Close,
        ]
    );
    assert!(!dialog_has_mode_switch());

    // Tab 只在弹窗层内循环，绝不穿透。
    let len = actions.len();
    st.focus_index = len - 1;
    assert_eq!(st.handle_key("tab", false), MigrationKeyOutcome::Consumed);
    assert_eq!(st.focus_index, 0);
    assert_eq!(st.handle_key("tab", true), MigrationKeyOutcome::Consumed);
    assert_eq!(st.focus_index, len - 1);
    // 任意其他键都被模态吞掉。
    assert_eq!(st.handle_key("delete", false), MigrationKeyOutcome::Consumed);
    assert_eq!(st.handle_key("a", false), MigrationKeyOutcome::Consumed);

    // 点击/聚焦某动作后 Enter 触发它。
    assert!(st.focus_action(MigrationAction::PickPath));
    assert_eq!(
        st.handle_key("enter", false),
        MigrationKeyOutcome::Trigger(MigrationAction::PickPath)
    );
    assert_eq!(
        st.handle_key("space", false),
        MigrationKeyOutcome::Trigger(MigrationAction::PickPath)
    );

    // 空闲时 Esc = 关闭。
    assert_eq!(st.handle_key("escape", false), MigrationKeyOutcome::Close);

    // 运行中 Esc = 取消当前任务，绝不直接关窗丢状态。
    st.set_source_path(Some(std::path::PathBuf::from("/tmp/src")));
    st.apply_scan(1, sample_scan());
    let flag = Arc::new(AtomicBool::new(false));
    st.begin_run(2, flag.clone());
    assert_eq!(st.focus_actions(), vec![MigrationAction::Cancel]);
    assert_eq!(st.handle_key("escape", false), MigrationKeyOutcome::Cancel);
    assert!(st.cancel_requested);
    assert!(flag.load(Ordering::Relaxed));
    assert!(st.open, "取消回包到达前不关闭弹窗");
    assert_eq!(
        st.handle_key("enter", false),
        MigrationKeyOutcome::Trigger(MigrationAction::Cancel)
    );
    st.apply_result(
        2,
        MigrationResultView {
            canceled: true,
            imported: 1,
            ..sample_result()
        },
    );
    assert_eq!(st.stage, MigrationStage::Done);
    assert!(st.result.as_ref().unwrap().canceled);
    assert_eq!(st.handle_key("escape", false), MigrationKeyOutcome::Close);
}

#[test]
fn migration_progress_and_results_are_request_and_library_scoped() {
    let mut st = MigrationState::new();
    st.open_modal(MigrationMode::Import, 3);
    st.set_source_path(Some(std::path::PathBuf::from("/tmp/src")));
    let flag = Arc::new(AtomicBool::new(false));
    st.begin_scan(10, flag.clone());
    // 迟到 / 串号回包必须丢弃。
    st.apply_scan(9, sample_scan());
    assert_eq!(st.stage, MigrationStage::Scanning);
    st.apply_scan(10, sample_scan());
    assert_eq!(st.stage, MigrationStage::Ready);

    let run_flag = Arc::new(AtomicBool::new(false));
    st.begin_run(11, run_flag.clone());
    st.apply_progress(
        10,
        MigrationProgressView {
            done: 2,
            total: 3,
            ..Default::default()
        },
    );
    assert_eq!(st.progress.as_ref().unwrap().done, 0);
    st.apply_progress(
        11,
        MigrationProgressView {
            phase: "copying".into(),
            done: 2,
            total: 3,
            imported: 2,
            ..Default::default()
        },
    );
    assert_eq!(st.progress.as_ref().unwrap().done, 2);
    st.apply_result(11, sample_result());
    assert_eq!(st.stage, MigrationStage::Done);
    let done = st.focus_actions();
    assert_eq!(done[0], MigrationAction::RevealResult);
    assert!(done.contains(&MigrationAction::ToggleIssues));
    assert!(done.contains(&MigrationAction::Again));
    assert_eq!(*done.last().unwrap(), MigrationAction::Close);

    // 切库使在途任务失效，迟到回包不再改写新图库界面。
    let cancel = Arc::new(AtomicBool::new(false));
    st.begin_scan(12, cancel);
    st.invalidate_library(4);
    // 切库后在途扫描被丢弃：迟到回包按旧请求号失效，界面停在初始步骤。
    assert!(!st.scanning);
    assert!(st.scan.is_none());
    st.apply_scan(12, sample_scan());
    assert_eq!(st.stage, MigrationStage::Setup);
    assert!(st.scan.is_none());
}

#[test]
fn migration_source_labels_and_ribbon_geometry() {
    assert_eq!(MigrationSource::Folder.label(), "文件夹");
    assert_eq!(MigrationSource::Eagle.label(), "Eagle");
    for source in [MigrationSource::Folder, MigrationSource::Eagle] {
        assert!(!source.label().contains(".library"));
        assert!(!source.label().to_lowercase().ends_with("library"));
    }
    let (w_folded, xs_folded) = migration_ribbon_layout(false);
    let (w_open, xs_open) = migration_ribbon_layout(true);
    assert_eq!(MIGRATION_RIBBON_TILE, 36.0);
    assert_eq!(MIGRATION_RIBBON_GAP, 7.0);
    assert_eq!(xs_open[1] - xs_open[0], 43.0, "悬停展开 7px 间隙");
    assert_eq!(xs_folded[1] - xs_folded[0], 27.0, "静置两枚图标部分叠压");
    assert!(w_open > w_folded);
    assert_eq!(w_open, 36.0 + 43.0);
    assert_eq!(w_folded, 36.0 + 27.0);
}

#[test]
fn migration_scope_blocks_background_shortcuts() {
    let scope = ScopeInputs {
        migration_dialog_open: true,
        settings_open: true,
        ..Default::default()
    }
    .resolve();
    assert_eq!(scope, KeyScope::Blocked(BlockKind::MigrationDialog));
    let export = crate::ui::settings_modal::settings_tab("migration");
    assert_eq!(export, Some(crate::ui::settings_modal::SettingsTab::Migration));
}

#[test]
fn migration_export_insufficient_space_blocks_primary_action() {
    let mut st = MigrationState::new();
    st.open_modal(MigrationMode::Export, 1);
    st.set_dest_path(Some(std::path::PathBuf::from("/tmp/out")));
    let cancel = Arc::new(AtomicBool::new(false));
    st.begin_scan(1, cancel);
    let mut scan = sample_scan();
    scan.insufficient_space = true;
    st.apply_scan(1, scan.clone());
    assert!(!st.primary_enabled(), "导出磁盘空间不足必须拦截开始");
    scan.insufficient_space = false;
    let cancel = Arc::new(AtomicBool::new(false));
    st.begin_scan(2, cancel);
    st.apply_scan(2, scan);
    assert!(st.primary_enabled());
}

#[test]
fn migration_reopen_preserves_result_and_settings_share_source_state() {
    let mut st = MigrationState::new();
    st.open_modal(MigrationMode::Import, 1);
    st.set_source_path(Some(std::path::PathBuf::from("/tmp/src")));
    let cancel = Arc::new(AtomicBool::new(false));
    st.begin_scan(1, cancel);
    st.apply_scan(1, sample_scan());
    let flag = Arc::new(AtomicBool::new(false));
    st.begin_run(2, flag);
    st.apply_result(2, sample_result());
    assert_eq!(st.stage, MigrationStage::Done);
    // 设置页「最近任务 → 打开」复开弹窗不得清空上一轮结果。
    st.open = false;
    st.open_modal(MigrationMode::Import, 1);
    assert_eq!(st.stage, MigrationStage::Done);
    assert!(st.result.is_some());
    // 设置分区来源切换走同一 MigrationState / 同一字形状态机。
    st.set_source(MigrationSource::Eagle);
    assert_eq!(st.source, MigrationSource::Eagle);
    assert_eq!(st.source.label(), "Eagle");
    assert_eq!(
        crate::state::migration::migration_ribbon_layout(true).1[1]
            - crate::state::migration::migration_ribbon_layout(true).1[0],
        MIGRATION_RIBBON_GAP + MIGRATION_RIBBON_TILE
    );
    // 切方向才会重置预检与结果。
    st.open_modal(MigrationMode::Export, 1);
    assert_eq!(st.stage, MigrationStage::Setup);
    assert!(st.result.is_none());
}

#[test]
fn settings_migration_section_reuses_shared_source_ribbon_component() {
    let settings_src = include_str!("../../src/ui/migration/settings.rs");
    assert!(
        settings_src.contains("render_migration_source_ribbon(&mig_style, cx)"),
        "设置分区必须复用弹窗的来源切换轨组件"
    );
    assert!(
        settings_src.contains("MigrationStyle::for_palette(&p)"),
        "设置分区必须复用同一迁移视觉 token"
    );
    assert!(!settings_src.contains("import_folder_btn"));
    // 设置页两个入口分别直达导入 / 导出独立界面。
    assert!(settings_src.contains("open_migration_modal(MigrationMode::Import"));
    assert!(settings_src.contains("open_migration_modal(MigrationMode::Export"));
    assert!(settings_src.contains("open_migration_modal(this.migration.mode"));
}

#[test]
fn split_migration_dialogs_have_exclusive_titles_and_no_mode_switch() {
    // 两模式标签互斥：标题与副标题均专属，绝无合并标题或「迁入」旧词。
    let import_title = modal_title(MigrationMode::Import);
    let export_title = modal_title(MigrationMode::Export);
    assert_eq!(import_title, "导入素材");
    assert_eq!(export_title, "导出整库");
    assert_ne!(import_title, "导入与导出");
    for (mode, title) in [
        (MigrationMode::Import, import_title),
        (MigrationMode::Export, export_title),
    ] {
        let subtitle = modal_subtitle(mode);
        assert!(!title.contains("导入与导出") && !subtitle.contains("导入与导出"));
        assert!(!title.contains("迁入") && !subtitle.contains("迁入"));
    }
    assert_ne!(
        modal_subtitle(MigrationMode::Import),
        modal_subtitle(MigrationMode::Export)
    );
    assert!(!dialog_has_mode_switch());

    // 导出界面焦点链只含导出相关项（无来源切换、无导入选项、无模式切换）。
    let mut st = MigrationState::new();
    st.open_modal(MigrationMode::Export, 1);
    assert_eq!(st.mode, MigrationMode::Export);
    assert_eq!(
        st.focus_actions(),
        vec![
            MigrationAction::PickPath,
            MigrationAction::ToggleMarkdown,
            MigrationAction::ToggleRedact,
            MigrationAction::ToggleZip,
            MigrationAction::Close,
        ]
    );
    // 两份界面互斥：重复打开另一入口自动呈现对应界面。
    st.open_modal(MigrationMode::Import, 1);
    assert_eq!(st.mode, MigrationMode::Import);
    assert!(st.focus_actions().contains(&MigrationAction::SourceEagle));
    assert!(!st.focus_actions().contains(&MigrationAction::ToggleMarkdown));

    // 弹窗源码不再渲染模式切换分段，也不含旧合并标题 / 迁入文案。
    let dialog_src = include_str!("../../src/ui/migration/dialog.rs");
    for banned in ["导入与导出", "迁入", "ModeImport", "ModeExport", "mig:mode:"] {
        assert!(
            !dialog_src.contains(banned),
            "独立弹窗源码不得残留模式切换/合并标题：{banned}"
        );
    }
    // 设置页菜单入口不再使用合并文案。
    let popup_src = include_str!("../../src/ui/content/popup.rs");
    assert!(!popup_src.contains("导入与导出"));
}
