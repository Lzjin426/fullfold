//! 四类本地图片目录预设与「挂载本机文件夹」弹窗的界面层回归（挂载于 ui/quiet_modal）。

use super::external_mount::{
    MOUNT_MODAL_W, default_mount_name, mount_escape_closes, mount_repo_kind, preset_hint,
    preset_pick_title, preset_title, validate_mount_selection,
};
use crate::settings::QuietRepoSettings;
use crate::state::external_search::{
    repo_kind_label, repo_kind_supports_local_tags, repo_path_kind_conflict, source_kind_for_repo,
};
use crate::ui::quiet_gallery_view::{
    OfflinePreservePlan, QuietRepo, external_repo_available, offline_preserve_plan,
    push_quiet_repo, quiet_repo_id,
};
use fullfold_core::ItemSourceKind;
use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_presets::{FolderPreset, PresetError};

fn repo(name: &str, path: &str, kind: ExternalRepoKind) -> QuietRepo {
    QuietRepo {
        id: quiet_repo_id(path),
        name: name.to_string(),
        path: path.to_string(),
        color: None,
        kind,
        available: true,
    }
}

#[test]
fn four_presets_map_to_distinct_repo_kinds_and_labels() {
    assert_eq!(MOUNT_MODAL_W, 420.0);
    assert_eq!(mount_repo_kind(FolderPreset::Any), ExternalRepoKind::Folder);
    assert_eq!(mount_repo_kind(FolderPreset::Logseq), ExternalRepoKind::Logseq);
    assert_eq!(mount_repo_kind(FolderPreset::SiYuan), ExternalRepoKind::SiYuan);
    assert_eq!(mount_repo_kind(FolderPreset::Screenshots), ExternalRepoKind::Screenshots);
    assert_eq!(mount_repo_kind(FolderPreset::Telegram), ExternalRepoKind::Telegram);

    let mut labels = Vec::new();
    for preset in FolderPreset::ALL {
        assert!(!preset_title(preset).trim().is_empty());
        assert!(!preset_hint(preset).trim().is_empty());
        assert!(!preset_pick_title(preset).trim().is_empty());
        let kind = preset.repo_kind();
        assert!(ExternalRepoKind::from_wire(kind.as_str()) == kind, "wire 往返不漂移");
        let label = repo_kind_label(kind);
        assert!(!labels.contains(&label), "四类来源名称必须可区分：{label}");
        labels.push(label);
        // 四类预设映射到本机文件夹来源组：搜索/只读引用/导入行为与 Folder 一致，
        // 但新来源不开放本地标签编辑，更不写回源目录。
        assert_eq!(source_kind_for_repo(kind), Some(ItemSourceKind::Folder));
        if preset != FolderPreset::Any {
            assert!(!repo_kind_supports_local_tags(kind), "新四类预设不开放本地标签编辑");
        }
    }
    assert!(repo_kind_supports_local_tags(ExternalRepoKind::Folder));
    assert!(ExternalRepoKind::Logseq.is_local_preset());
    assert!(ExternalRepoKind::SiYuan.is_local_preset());
    assert!(ExternalRepoKind::Screenshots.is_local_preset());
    assert!(ExternalRepoKind::Telegram.is_local_preset());
    assert!(!ExternalRepoKind::Folder.is_local_preset());
}

#[test]
fn mount_validation_surfaces_human_errors_and_allows_manual_rechoose() {
    let base = tempfile::tempdir().unwrap();
    let png_parent = base.path().join("Logseq");
    std::fs::create_dir_all(png_parent.join("pages")).unwrap();
    std::fs::create_dir_all(png_parent.join("assets")).unwrap();
    std::fs::write(png_parent.join("assets/a.png"), b"x").unwrap();

    let resolved = validate_mount_selection(FolderPreset::Logseq, &png_parent).unwrap();
    assert!(resolved.scan_root.ends_with("assets"));
    assert_eq!(default_mount_name(FolderPreset::Logseq, &resolved), "Logseq 素材");

    // 非预设结构：报人话错误（可翻译源文案），目录保留给用户手选正确目录。
    let wrong = base.path().join("Wrong");
    std::fs::create_dir_all(&wrong).unwrap();
    let err = validate_mount_selection(FolderPreset::Logseq, &wrong).unwrap_err();
    assert_eq!(err, PresetError::LogseqNotVault);
    assert!(!err.message().is_empty());

    let shots = base.path().join("Shots");
    std::fs::create_dir_all(&shots).unwrap();
    let resolved = validate_mount_selection(FolderPreset::Screenshots, &shots).unwrap();
    assert_eq!(default_mount_name(FolderPreset::Screenshots, &resolved), "截图目录");

    let missing = base.path().join("Missing");
    assert_eq!(
        validate_mount_selection(FolderPreset::Telegram, &missing).unwrap_err(),
        PresetError::Missing
    );
}

#[test]
fn duplicate_mount_detects_same_physical_dir_across_variants_and_kinds() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("Shots");
    std::fs::create_dir_all(&dir).unwrap();
    let canonical = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(&dir).unwrap(),
    )
    .display()
    .to_string();
    assert!(!canonical.starts_with(r"\\?\"));
    let dotted = format!("{canonical}/./sub/..");

    let mut repos = Vec::new();
    let (ix, added) = push_quiet_repo(&mut repos, ExternalRepoKind::Screenshots, "截图目录", &canonical);
    assert!(added);
    assert_eq!(ix, 0);

    // 同一物理目录换写法再次挂载：识别为同一仓库，不新增重复行。
    #[cfg(windows)]
    {
        // Windows `\\?\` verbatim 前缀与带 ./.. 的写法。
        let verbatim = format!("\\\\?\\{canonical}");
        for variant in [&verbatim, &dotted] {
            let (ix2, added2) =
                push_quiet_repo(&mut repos, ExternalRepoKind::Screenshots, "重复", variant);
            assert!(!added2, "同一物理目录不得重复挂载：{variant}");
            assert_eq!(ix2, ix);
        }
        assert_eq!(repos.len(), 1);

        // 同一物理目录换来源类型：复用既有「该路径已作为…挂载」冲突检测。
        for kind in [
            ExternalRepoKind::Folder,
            ExternalRepoKind::Logseq,
            ExternalRepoKind::SiYuan,
            ExternalRepoKind::Telegram,
        ] {
            assert_eq!(
                repo_path_kind_conflict(&repos, kind, &verbatim),
                Some(ExternalRepoKind::Screenshots),
                "kind={kind:?}"
            );
        }
        // 同类型不算冲突（走既有「已在侧栏 / 未重复接入」提示分支）。
        assert_eq!(
            repo_path_kind_conflict(&repos, ExternalRepoKind::Screenshots, &dotted),
            None
        );
    }
    #[cfg(unix)]
    {
        // POSIX 不把 `\\?\` 当作路径前缀：用真实存在的路径变体覆盖
        // `./..`、尾斜杠与符号链接别名，并确认换来源类型冲突检测同样命中。
        let trailing = format!("{canonical}/");
        let alias = base.path().join("ShotsAlias");
        let alias_ok = std::os::unix::fs::symlink(&dir, &alias).is_ok();
        let alias_text = alias.display().to_string();
        let mut variants = vec![dotted.clone(), trailing];
        if alias_ok {
            variants.push(alias_text.clone());
            assert_eq!(quiet_repo_id(&alias_text), quiet_repo_id(&canonical));
        }
        for variant in &variants {
            let (ix2, added2) =
                push_quiet_repo(&mut repos, ExternalRepoKind::Screenshots, "重复", variant);
            assert!(!added2, "同一物理目录不得重复挂载：{variant}");
            assert_eq!(ix2, ix);
        }
        assert_eq!(repos.len(), 1);
        for variant in &variants {
            for kind in [
                ExternalRepoKind::Folder,
                ExternalRepoKind::Logseq,
                ExternalRepoKind::SiYuan,
                ExternalRepoKind::Telegram,
            ] {
                assert_eq!(
                    repo_path_kind_conflict(&repos, kind, variant),
                    Some(ExternalRepoKind::Screenshots),
                    "kind={kind:?} variant={variant}"
                );
            }
            assert_eq!(
                repo_path_kind_conflict(&repos, ExternalRepoKind::Screenshots, variant),
                None
            );
        }
    }
    // junction 别名同样命中同一仓库。
    #[cfg(windows)]
    {
        let alias = base.path().join("ShotsAlias");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&alias)
            .arg(&dir)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            assert_eq!(quiet_repo_id(&alias.display().to_string()), quiet_repo_id(&canonical));
            assert_eq!(
                repo_path_kind_conflict(&repos, ExternalRepoKind::Folder, &alias.display().to_string()),
                Some(ExternalRepoKind::Screenshots)
            );
        }
    }

    // 持久化往返保留新类型，不引入任何同步/上传字段。
    let saved = vec![QuietRepoSettings {
        name: "Logseq 素材".into(),
        path: canonical.clone(),
        color: None,
        kind: ExternalRepoKind::Logseq,
        cached_item_count: Some(3),
    }];
    let raw = serde_json::to_string(&saved).unwrap();
    let parsed: Vec<QuietRepoSettings> = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed, saved);
    assert!(!raw.contains("sync") && !raw.contains("upload"));
}

#[test]
fn offline_permission_loss_keeps_list_then_retries_to_recovery() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("Shots");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(external_repo_available(ExternalRepoKind::Screenshots, &dir.display().to_string()));

    // 有当前列表：断网/权限丢失时保留当前列表（不清空、不闪错误页）。
    assert_eq!(offline_preserve_plan(true, false), OfflinePreservePlan::KeepCurrentList);
    assert_eq!(offline_preserve_plan(true, true), OfflinePreservePlan::KeepCurrentList);
    // 冷启动离线但有磁盘缓存索引：恢复缓存列表 + 温和离线提示。
    assert_eq!(offline_preserve_plan(false, true), OfflinePreservePlan::RestoreDiskCache);
    // 既无列表也无缓存才落错误态，且侧栏入口仍保留。
    assert_eq!(offline_preserve_plan(false, false), OfflinePreservePlan::ShowError);

    // 目录移走后可用性转为离线（保留入口），恢复后重新可用。
    let moved = base.path().join("Moved");
    std::fs::rename(&dir, &moved).unwrap();
    assert!(!external_repo_available(ExternalRepoKind::Screenshots, &dir.display().to_string()));
    std::fs::rename(&moved, &dir).unwrap();
    assert!(external_repo_available(ExternalRepoKind::Screenshots, &dir.display().to_string()));
    let repo_row = repo("截图目录", &dir.display().to_string(), ExternalRepoKind::Screenshots);
    assert_eq!(repo_row.kind, ExternalRepoKind::Screenshots);

    // 权限丢失（Windows icacls）：可用性判定必须变为不可用；恢复后重新可用。
    #[cfg(windows)]
    {
        let deny = std::process::Command::new("icacls")
            .arg(&dir)
            .args(["/deny", "*S-1-1-0:(OI)(CI)(R)"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if deny && std::fs::read_dir(&dir).is_err() {
            assert!(!external_repo_available(
                ExternalRepoKind::Screenshots,
                &dir.display().to_string()
            ));
            let _ = std::process::Command::new("icacls")
                .arg(&dir)
                .args(["/remove:d", "*S-1-1-0"])
                .output();
            assert!(external_repo_available(
                ExternalRepoKind::Screenshots,
                &dir.display().to_string()
            ));
        } else {
            let _ = std::process::Command::new("icacls")
                .arg(&dir)
                .args(["/remove:d", "*S-1-1-0"])
                .output();
        }
    }
}

#[test]
fn mount_dialog_titles_and_hints_are_explicit_for_every_preset() {
    assert_eq!(preset_title(FolderPreset::Any), "接入本机文件夹");
    assert_eq!(preset_title(FolderPreset::Logseq), "接入 Logseq 仓库");
    assert_eq!(preset_title(FolderPreset::SiYuan), "接入思源笔记");
    assert_eq!(preset_title(FolderPreset::Screenshots), "接入截图目录");
    assert_eq!(preset_title(FolderPreset::Telegram), "接入 Telegram 已另存目录");
    let mut titles = Vec::new();
    for preset in FolderPreset::ALL {
        let title = preset_title(preset);
        let hint = preset_hint(preset);
        assert!(!title.trim().is_empty());
        assert!(!hint.trim().is_empty());
        assert!(!preset_pick_title(preset).trim().is_empty());
        assert!(!titles.contains(&title), "预设标题必须可区分：{title}");
        titles.push(title);
    }
}

fn app_source(rel: &str) -> String {
    std::fs::read_to_string(format!("{}/src/{rel}", env!("CARGO_MANIFEST_DIR")))
        .unwrap_or_else(|err| panic!("读取 {rel} 失败：{err}"))
}

#[test]
fn mount_escape_closes_without_focus_and_respects_composition_and_repeat() {
    assert!(
        mount_escape_closes("escape", false, false),
        "无焦点时 Esc 也要能关闭挂载弹窗"
    );
    assert!(
        !mount_escape_closes("escape", false, true),
        "IME 组字中的 Esc 只交给输入法取消候选"
    );
    assert!(
        !mount_escape_closes("escape", true, false),
        "长按重复 Esc 不连续穿透"
    );
    assert!(!mount_escape_closes("enter", false, false));
}

#[test]
fn mount_dialog_owns_root_keys_and_restores_root_focus() {
    let mount = app_source("ui/quiet_modal/external_mount.rs");
    assert!(
        mount.contains("pub fn close_external_mount_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>)")
    );
    assert!(mount.contains("self.grid_focus.focus(window, cx);"));
    assert!(mount.contains("pub(crate) fn handle_external_mount_modal_key"));
    assert!(
        mount.contains("focus_handle(cx).is_focused(window)"),
        "名称输入框焦点必须读取真实焦点句柄，不能只靠手工布尔值"
    );
    for obsolete in [
        "preset_menu_open",
        "set_external_mount_preset",
        "guard_switches",
        "mount:skip-cloud",
        "mount:keep-offline",
    ] {
        assert!(!mount.contains(obsolete), "挂载弹窗仍残留已删除入口：{obsolete}");
    }
    let keyboard = app_source("app/keyboard.rs");
    assert!(
        keyboard.contains("self.handle_external_mount_modal_key(ev, window, cx)"),
        "根键盘必须先于图库/全局快捷键消费挂载弹窗按键"
    );
    let search = app_source("app/keyboard_search.rs");
    assert!(
        search.contains("dialog.name_input.read(cx).is_composing()"),
        "挂载弹窗名称输入框的 IME 组字必须进入 any_input_composing"
    );
    assert!(
        search.contains("|| self.quiet.external_mount.is_some()"),
        "弹窗打开时全局搜索快捷键不得穿透到背景"
    );
}
