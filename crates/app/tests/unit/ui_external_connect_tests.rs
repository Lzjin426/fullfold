//! 统一外部仓库接入弹窗回归：共享壳契约、Quiet/Obsidian 手选只读校验与确认语义。

use super::connect_dialog::{CONNECT_MODAL_W, ConnectDialogTarget};
use crate::i18n::{Lang, translate_for};
use crate::quiet_cli::QuietLibrary;
use crate::ui::obsidian_picker::{
    ObsidianPicker, obsidian_picker_selection, validate_obsidian_vault_folder,
};
use crate::ui::quiet_repo_picker::{
    QuietRepoPicker, quiet_picker_selection, validate_quiet_library_dir,
};
use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_source::ObsidianVault;

fn app_source(rel: &str) -> String {
    std::fs::read_to_string(format!("{}/src/{rel}", env!("CARGO_MANIFEST_DIR")))
        .unwrap_or_else(|err| panic!("读取 {rel} 失败：{err}"))
}

#[::core::prelude::v1::test]
fn unified_connect_dialogs_share_shell_and_titles() {
    assert_eq!(CONNECT_MODAL_W, 420.0);
    assert_eq!(ConnectDialogTarget::QuietRepo.prefix(), "qrp");
    assert_eq!(ConnectDialogTarget::Obsidian.prefix(), "obp");
    assert_eq!(ConnectDialogTarget::ExternalMount.confirm_key(), "mount:submit");

    let shell = app_source("ui/quiet_modal/connect_dialog.rs");
    for needle in [
        "modal_shell::centered()",
        ".max_h(px(max_shell_h))",
        ".overflow_y_scrollbar()",
        "external_repo_icon(",
        ".child(crate::i18n::t(\"接入\"))",
        ".child(props.readonly_notice)",
        "mount_escape_closes(",
    ] {
        assert!(shell.contains(needle), "共享接入壳缺少：{needle}");
    }
    for (label, rel) in [
        ("Quiet 仓库", "ui/quiet_repo_picker.rs"),
        ("Obsidian 仓库", "ui/obsidian_picker.rs"),
        ("外部文件夹挂载", "ui/quiet_modal/external_mount.rs"),
    ] {
        let src = app_source(rel);
        assert!(
            src.contains("self.render_connect_dialog("),
            "{label} 必须复用共享接入弹窗组件"
        );
        assert!(
            !src.contains("modal_shell::frame()"),
            "{label} 不得自造弹窗遮罩/壳层"
        );
    }
    assert!(app_source("ui/quiet_modal/external_mount.rs").contains("\"接入本机文件夹\""));
    assert!(app_source("ui/quiet_repo_picker.rs").contains("接入 Quiet 仓库"));
    assert!(app_source("ui/obsidian_picker.rs").contains("接入 Obsidian 仓库"));
    assert!(!app_source("ui/quiet_repo_picker.rs").contains("h(px(shell_h))"));
    assert!(!app_source("ui/obsidian_picker.rs").contains("h(px(shell_h))"));
    assert!(!app_source("ui/quiet_modal/external_mount.rs").contains("top_centered"));
}

#[::core::prelude::v1::test]
fn close_and_cancel_paths_return_root_focus_for_all_connect_dialogs() {
    let quiet = app_source("ui/quiet_repo_picker.rs");
    let quiet_close = quiet
        .split("pub fn close_quiet_repo_picker")
        .nth(1)
        .expect("close_quiet_repo_picker");
    assert!(quiet_close[..quiet_close.find("pub fn handle_quiet_repo_picker_libraries").unwrap_or(quiet_close.len())]
        .contains("self.grid_focus.focus(window, cx);"));
    let obsidian = app_source("ui/obsidian_picker.rs");
    let obsidian_close = obsidian
        .split("pub fn close_obsidian_picker")
        .nth(1)
        .expect("close_obsidian_picker");
    assert!(obsidian_close[..obsidian_close.find("pub fn handle_obsidian_vaults").unwrap_or(obsidian_close.len())]
        .contains("self.grid_focus.focus(window, cx);"));
    let keyboard = app_source("app/keyboard.rs");
    assert!(keyboard.contains("self.close_obsidian_picker(window, cx);"));
    assert!(keyboard.contains("self.close_quiet_repo_picker(window, cx);"));
}

#[::core::prelude::v1::test]
fn quiet_manual_selection_validates_quiet_source_and_keeps_plain_folder_out() {
    let base = tempfile::tempdir().unwrap();
    let valid = base.path().join("QuietLib");
    std::fs::create_dir_all(valid.join(".assets")).unwrap();
    std::fs::write(valid.join(".assets/a.png"), b"x").unwrap();
    std::fs::write(valid.join("doc.md"), b"![a](.assets/a.png)").unwrap();
    let got = validate_quiet_library_dir(&valid).unwrap();
    assert_eq!(got.name, "QuietLib");
    let canonical = std::fs::canonicalize(&valid).unwrap();
    assert_eq!(
        got.path,
        fullfold_core::quiet_gallery::strip_verbatim_path(&canonical)
            .display()
            .to_string()
    );

    // 仅有图片的普通文件夹不是 Quiet 库，不能伪装成 Quiet 来源接入。
    let plain = base.path().join("PlainPics");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("photo.png"), b"x").unwrap();
    let err = validate_quiet_library_dir(&plain).unwrap_err();
    assert!(err.contains("不是 Quiet 库"), "{err}");
    assert!(validate_quiet_library_dir(&base.path().join("missing")).is_err());

    // `.quiet` 空库结构同样通过（真实 Quiet 库可能暂时没有文档/资产）。
    let empty_quiet = base.path().join("EmptyQuiet");
    std::fs::create_dir_all(empty_quiet.join(".quiet")).unwrap();
    assert!(validate_quiet_library_dir(&empty_quiet).is_ok());

    // 自动发现必须点选后确认：未选中不可接入，点选路径后返回对应库。
    let mut picker = QuietRepoPicker {
        loading: false,
        bin: None,
        libraries: vec![QuietLibrary {
            name: "QuietLib".into(),
            path: got.path.clone(),
            is_default: true,
            available: true,
        }],
        error: None,
        selected: None,
        manual: None,
        manual_error: None,
    };
    assert!(quiet_picker_selection(&picker).is_none());
    picker.selected = Some(got.path.clone());
    assert_eq!(
        quiet_picker_selection(&picker),
        Some(("QuietLib".to_string(), got.path.clone()))
    );
    assert!(app_source("ui/quiet_repo_picker.rs")
        .contains("ExternalRepoKind::Quiet"));
}

#[::core::prelude::v1::test]
fn obsidian_manual_selection_validates_vault_and_resolves_attachment_root() {
    let base = tempfile::tempdir().unwrap();
    let vault_root = base.path().join("SecondBrain");
    std::fs::create_dir_all(vault_root.join(".obsidian")).unwrap();
    std::fs::create_dir_all(vault_root.join("assets")).unwrap();
    std::fs::write(
        vault_root.join(".obsidian/app.json"),
        r#"{"attachmentFolderPath":"assets"}"#,
    )
    .unwrap();
    std::fs::write(vault_root.join("assets/photo.png"), b"x").unwrap();

    let vault = validate_obsidian_vault_folder(&vault_root).unwrap();
    let canonical = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(&vault_root).unwrap(),
    );
    assert_eq!(vault.root, canonical);
    assert_eq!(vault.scan_root, canonical.join("assets"));
    assert_eq!(vault.attachment_rel().as_deref(), Some("assets"));
    assert_eq!(vault.name, "SecondBrain");

    // 普通文件夹/只含附件目录但没有 .obsidian 的目录不能当作 Obsidian 库接入。
    let plain = base.path().join("Plain");
    std::fs::create_dir_all(plain.join("assets")).unwrap();
    let err = validate_obsidian_vault_folder(&plain).unwrap_err();
    assert!(err.contains("不是 Obsidian 库"), "{err}");
    assert!(validate_obsidian_vault_folder(&base.path().join("missing")).is_err());

    let root_text = vault.root.display().to_string();
    let mut picker = ObsidianPicker {
        loading: false,
        vaults: vec![ObsidianVault {
            name: vault.name.clone(),
            root: vault.root.clone(),
            scan_root: vault.scan_root.clone(),
            attachment_folder: vault.attachment_folder.clone(),
            attachment_raw: vault.attachment_raw.clone(),
            attachment_missing: vault.attachment_missing,
        }],
        selected: None,
        manual: None,
        manual_error: None,
    };
    assert!(obsidian_picker_selection(&picker).is_none());
    picker.selected = Some(root_text.clone());
    let selected = obsidian_picker_selection(&picker).unwrap();
    assert_eq!(selected.root.display().to_string(), root_text);
    assert_eq!(selected.scan_root, canonical.join("assets"));
    assert_eq!(ExternalRepoKind::Obsidian.as_str(), "obsidian");
    assert!(app_source("ui/obsidian_picker.rs")
        .contains("ExternalRepoKind::Obsidian"));
}

#[::core::prelude::v1::test]
fn connect_dialog_copy_is_translated_in_english() {
    for key in [
        "接入",
        "接入本机文件夹",
        "接入 Quiet 仓库",
        "未检测到本机 Quiet 库",
        "可先在 Quiet 中打开或添加库，也可以手动选择库文件夹。",
        "未检测到本机 Obsidian 库",
        "可先在 Obsidian 中打开一个库，也可以手动选择库文件夹。",
        "所选目录是 Logseq 数据库版图谱，当前仅支持文件版；请选择含 logseq/config.edn 的文件版图谱",
        "正在读取本机 Logseq 图谱…",
        "未检测到本机 Logseq 图谱",
        "可先打开 Logseq 文件版图谱，或手动选择文件夹。",
        "正在读取本机思源工作空间…",
        "未检测到本机思源工作空间",
        "可先打开思源工作空间，或手动选择文件夹。",
        "仅浏览思源 data/assets/，不扫内部数据",
        "待确认",
        "读取本机登记信息失败，请手动选择文件夹",
        "本机登记信息格式无法识别，请手动选择文件夹",
    ] {
        assert_ne!(translate_for(Lang::En, key), key, "缺少英文译文：{key}");
    }
}

#[::core::prelude::v1::test]
fn logseq_and_siyuan_dialog_reuse_shared_shell_with_discovery_and_manual_fallback() {
    use fullfold_core::external_presets::FolderPreset;
    use fullfold_core::external_registry::preset_supports_discovery;

    assert!(preset_supports_discovery(FolderPreset::Logseq));
    assert!(preset_supports_discovery(FolderPreset::SiYuan));
    for preset in [
        FolderPreset::Any,
        FolderPreset::Screenshots,
        FolderPreset::Telegram,
    ] {
        assert!(!preset_supports_discovery(preset));
    }

    let mount = app_source("ui/quiet_modal/external_mount.rs");
    for needle in [
        "Job::ExternalPresetDiscover(preset)",
        "preset_supports_discovery(preset)",
        "handle_external_mount_candidates",
        "select_external_mount_candidate",
        "connect_loading_row(",
        "connect_empty_block(",
        "connect_list_card(",
        "mount:candidate:{ix}",
        "mount:manual",
        "mount:choose",
        "mount:name",
        "待确认",
        "needs_confirmation",
        "self.grid_focus.focus(window, cx);",
    ] {
        assert!(mount.contains(needle), "Logseq/思源发现弹窗缺少：{needle}");
    }
    assert_eq!(ConnectDialogTarget::ExternalMount.confirm_key(), "mount:submit");
    assert!(app_source("ui/quiet_modal/connect_dialog.rs").contains("target.confirm_key()"));
    let cmd = app_source("devtools/commands_mount.rs");
    assert!(cmd.contains("\"select\" =>"));
    assert!(cmd.contains("select_external_mount_candidate(arg, window, cx)"));
    let probe = app_source("devtools/rw_probe.rs");
    for needle in [
        "\"loading\": dialog.loading",
        "\"discovery_error\": dialog.discovery_error",
        "\"candidates\": candidates",
        "\"needs_confirmation\": candidate.needs_confirmation",
        "(\"mount:manual\", \"external_mount_manual\")",
        "(\"mount:candidate:0\", \"external_mount_candidate_first\")",
        "(\"mount:submit\", \"external_mount_submit\")",
    ] {
        assert!(probe.contains(needle), "devtools 外部挂载探针缺少：{needle}");
    }
}
