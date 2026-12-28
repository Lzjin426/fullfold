//! Logseq 文件版 / 思源工作空间只读发现回归。

use std::path::{Path, PathBuf};

use fullfold_core::external_presets::{FolderPreset, PresetError, validate_preset_dir};
use fullfold_core::external_registry::{
    discover_preset_candidates_from_home, preset_supports_discovery,
};

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn logseq_file_vault(root: &Path) {
    write(&root.join("logseq/config.edn"), b"{}\n");
    write(&root.join("pages/note.md"), b"# note\n");
    write(&root.join("journals/2026_12_28.md"), b"# journal\n");
    write(&root.join("assets/photo.png"), b"png");
}

/// 按真实磁盘路径和去 verbatim 契约独立推导期望值，不调用被测路径实现。
fn physical_path_without_verbatim(path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap();
    let text = canonical.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    canonical
}

fn assert_no_verbatim_prefix(path: &Path) {
    let text = path.to_string_lossy();
    assert!(
        !text.starts_with(r"\\?\") && !text.starts_with("//?/"),
        "路径不应保留 verbatim 前缀：{text}"
    );
}

fn register_logseq(home: &Path, root_text: &str, extra_suffix: &str) -> PathBuf {
    let dir = home.join(".logseq").join("graphs");
    std::fs::create_dir_all(&dir).unwrap();
    // Logseq Electron 端在 Windows 选择目录时先经 `fix-win-path!` 把 `\` 归一为 `/`，
    // 再由 `sanitize-graph-name` 把 `/` 写成 `++`、`:` 写成 `+3A+`；文件名不含 `\`。
    let normalized = if cfg!(windows) {
        root_text.replace('\\', "/")
    } else {
        root_text.to_string()
    };
    let encoded = normalized.replace('/', "++").replace(':', "+3A+");
    if cfg!(windows) {
        assert!(
            !encoded.contains('\\'),
            "Windows transit 文件名不应包含反斜杠：{encoded}"
        );
    }
    let path = dir.join(format!("logseq_local_{encoded}{extra_suffix}.transit"));
    // 刻意写入非 EDN 内容：发现逻辑只读文件名，不读取缓存正文。
    std::fs::write(&path, b"\x00not-edn").unwrap();
    path
}

fn siyuan_with_conf(root: &Path, conf: &[u8]) {
    write(&root.join("conf/conf.json"), conf);
    write(&root.join("data/assets/a.png"), b"png");
}

fn siyuan_workspace(root: &Path) {
    // 现代真实结构：kernelVersion 位于 system 下；旧版结构则依赖已知配置段组合。
    siyuan_with_conf(
        root,
        br#"{"appearance":{},"editor":{},"system":{"kernelVersion":"3.9.0"},"lang":"zh_CN"}"#,
    );
    write(&root.join("data/storage/leak.png"), b"leak");
}

#[test]
fn logseq_discovers_file_vaults_from_transit_names_only_and_filters_bad_entries() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("home");
    let graph_dir = base.path().join("graphs");
    std::fs::create_dir_all(&home).unwrap();

    let alpha = graph_dir.join("AlphaVault");
    logseq_file_vault(&alpha);
    let zeta = graph_dir.join("ZetaVault");
    logseq_file_vault(&zeta);
    let outside = base.path().join("outside");
    write(&outside.join("leak.png"), b"leak");

    register_logseq(&home, &alpha.display().to_string(), "");
    // 同一物理目录的 `./` 别名：必须按规范化路径去重。
    register_logseq(
        &home,
        &format!("{}/.", alpha.display()),
        "",
    );
    register_logseq(&home, &zeta.display().to_string(), "");

    // 以下都必须被过滤：非 logseq_local_ / 非 .transit / 失效路径 / 非库 / 缺 config /
    // 数据库版 / 缺 assets / assets 越界链接。
    let registry = home.join(".logseq").join("graphs");
    write(&registry.join("other.transit"), b"x");
    write(&registry.join("logseq_local_alpha.transit"), b"x");
    write(&registry.join("logseq_local_alpha.txt"), b"x");
    std::fs::create_dir_all(registry.join("logseq_local_dir.transit")).unwrap();
    register_logseq(&home, "/definitely/not/here", "");
    let plain = graph_dir.join("PlainFolder");
    std::fs::create_dir_all(plain.join("assets")).unwrap();
    register_logseq(&home, &plain.display().to_string(), "");
    let no_config = graph_dir.join("NoConfig");
    write(&no_config.join("pages/a.md"), b"# a\n");
    write(&no_config.join("assets/a.png"), b"png");
    register_logseq(&home, &no_config.display().to_string(), "");
    let db_version = graph_dir.join("DbVersion");
    logseq_file_vault(&db_version);
    write(&db_version.join("db.sqlite"), b"sqlite");
    register_logseq(&home, &db_version.display().to_string(), "");
    let no_assets = graph_dir.join("NoAssets");
    write(&no_assets.join("logseq/config.edn"), b"{}\n");
    write(&no_assets.join("pages/a.md"), b"# a\n");
    register_logseq(&home, &no_assets.display().to_string(), "");
    // 图谱目录恰好叫 assets 时也不能误把整个图谱当作附件根。
    let named_assets = graph_dir.join("assets");
    logseq_file_vault(&named_assets);
    register_logseq(&home, &named_assets.display().to_string(), "");
    #[cfg(unix)]
    {
        let escape = graph_dir.join("EscapeVault");
        write(&escape.join("logseq/config.edn"), b"{}\n");
        std::os::unix::fs::symlink(&outside, escape.join("assets")).unwrap();
        register_logseq(&home, &escape.display().to_string(), "");
    }

    let got = discover_preset_candidates_from_home(&home, FolderPreset::Logseq).unwrap();
    let names: Vec<&str> = got.iter().map(|candidate| candidate.name.as_str()).collect();
    assert_eq!(names, vec!["AlphaVault", "ZetaVault"]);
    assert_eq!(got.len(), 2);
    for candidate in &got {
        let physical_root = graph_dir.join(&candidate.name);
        let expected_root = physical_path_without_verbatim(&physical_root);
        let expected_scan = physical_path_without_verbatim(&physical_root.join("assets"));
        assert_no_verbatim_prefix(&candidate.root);
        assert_no_verbatim_prefix(&candidate.scan_root);
        assert_eq!(candidate.root, expected_root);
        assert_eq!(candidate.scan_root, expected_scan);
        assert!(candidate.scan_root.starts_with(&candidate.root));
    }

    assert!(!preset_supports_discovery(FolderPreset::Any));
    assert!(!preset_supports_discovery(FolderPreset::Telegram));
    assert!(preset_supports_discovery(FolderPreset::Logseq));
    assert!(preset_supports_discovery(FolderPreset::SiYuan));
    assert!(
        discover_preset_candidates_from_home(&home, FolderPreset::Any)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn logseq_missing_registry_is_empty_and_unreadable_shape_is_error() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("empty-home");
    std::fs::create_dir_all(&home).unwrap();
    assert!(
        discover_preset_candidates_from_home(&home, FolderPreset::Logseq)
            .unwrap()
            .is_empty()
    );

    // `.logseq/graphs` 是普通文件而不是目录：报告读取失败，交给界面提示手选。
    let broken = base.path().join("broken-home");
    write(&broken.join(".logseq/graphs"), b"not a directory");
    assert_eq!(
        discover_preset_candidates_from_home(&broken, FolderPreset::Logseq).unwrap_err(),
        fullfold_core::external_registry::PresetDiscoveryError::Unreadable
    );
}

#[test]
fn logseq_database_version_is_rejected_by_preset_validation() {
    let base = tempfile::tempdir().unwrap();
    let db_graph = base.path().join("DbGraph");
    logseq_file_vault(&db_graph);
    write(&db_graph.join("db.sqlite"), b"sqlite");
    assert_eq!(
        validate_preset_dir(FolderPreset::Logseq, &db_graph).unwrap_err(),
        PresetError::LogseqDatabaseVersion
    );
    assert_eq!(
        validate_preset_dir(FolderPreset::Logseq, &db_graph.join("assets")).unwrap_err(),
        PresetError::LogseqDatabaseVersion
    );

    // 普通文件版图谱仍按既有规则解析 assets/。
    let file_graph = base.path().join("FileGraph");
    logseq_file_vault(&file_graph);
    let resolved = validate_preset_dir(FolderPreset::Logseq, &file_graph).unwrap();
    assert_no_verbatim_prefix(&resolved.selected_root);
    assert_no_verbatim_prefix(&resolved.scan_root);
    assert_eq!(
        resolved.selected_root,
        physical_path_without_verbatim(&file_graph)
    );
    assert_eq!(
        resolved.scan_root,
        physical_path_without_verbatim(&file_graph.join("assets"))
    );
}

#[test]
fn siyuan_discovers_valid_workspaces_dedupes_and_filters_bad_entries() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("home");
    let workspaces = base.path().join("workspaces");
    std::fs::create_dir_all(&home).unwrap();

    let alpha = workspaces.join("AlphaWork");
    siyuan_workspace(&alpha);
    let zeta = workspaces.join("ZetaWork");
    // 旧版无 kernelVersion，但具备多个可信 SiYuan 配置段/字段：直接确认。
    siyuan_with_conf(
        &zeta,
        br#"{"appearance":{},"editor":{},"fileTree":{},"lang":"zh_CN"}"#,
    );
    // 仅登记 + conf.json + data/assets，配置证据不足：保留为待确认候选，不静默丢弃。
    let pending = workspaces.join("PendingWork");
    siyuan_with_conf(&pending, br#"{"unrelated":true}"#);
    let sparse = workspaces.join("NoKernelOnlyLang");
    siyuan_with_conf(&sparse, br#"{"lang":"zh_CN"}"#);
    // 明确写出的 kernelVersion 不区分大小写地识别，值必须是有效非空字符串。
    let case_work = workspaces.join("CaseWork");
    siyuan_with_conf(&case_work, br#"{"System":{"KernelVersion":"3.9.0"}}"#);
    let outside = base.path().join("outside");
    write(&outside.join("leak.png"), b"leak");

    let missing_conf = workspaces.join("NoConf");
    write(&missing_conf.join("data/assets/a.png"), b"png");
    let bad_conf = workspaces.join("BadConf");
    siyuan_with_conf(&bad_conf, b"not json");
    let wrong_shape = workspaces.join("WrongShape");
    siyuan_with_conf(&wrong_shape, br#"[]"#);
    let invalid_kernel = workspaces.join("InvalidKernel");
    siyuan_with_conf(
        &invalid_kernel,
        br#"{"appearance":{},"editor":{},"system":{"kernelVersion":123}}"#,
    );
    let empty_kernel = workspaces.join("EmptyKernel");
    siyuan_with_conf(&empty_kernel, br#"{"kernelVersion":"  "}"#);
    let no_assets = workspaces.join("NoAssets");
    write(
        &no_assets.join("conf/conf.json"),
        br#"{"appearance":{},"editor":{},"system":{"kernelVersion":"3.9.0"}}"#,
    );
    write(&no_assets.join("data/storage/leak.png"), b"leak");
    // 非法配置即使结构齐全也必须拒绝；未登记目录即使配置完整也不能被自动发现。
    let unregistered = workspaces.join("Unregistered");
    siyuan_workspace(&unregistered);

    let mut entries = vec![
        serde_json::json!(alpha.display().to_string()),
        serde_json::json!(format!("{}/.", alpha.display())),
        serde_json::json!(format!("  {}  ", zeta.display())),
        serde_json::json!(pending.display().to_string()),
        serde_json::json!(sparse.display().to_string()),
        serde_json::json!(case_work.display().to_string()),
        serde_json::json!(123),
        serde_json::Value::Null,
        serde_json::json!(""),
        serde_json::json!("relative/workspace"),
        serde_json::json!(base.path().join("missing").display().to_string()),
        serde_json::json!(missing_conf.display().to_string()),
        serde_json::json!(bad_conf.display().to_string()),
        serde_json::json!(wrong_shape.display().to_string()),
        serde_json::json!(invalid_kernel.display().to_string()),
        serde_json::json!(empty_kernel.display().to_string()),
        serde_json::json!(no_assets.display().to_string()),
    ];
    #[cfg(unix)]
    {
        let escape = workspaces.join("EscapeWork");
        write(
            &escape.join("conf/conf.json"),
            br#"{"appearance":{},"editor":{},"system":{"kernelVersion":"3.9.0"}}"#,
        );
        std::fs::create_dir_all(escape.join("data")).unwrap();
        std::os::unix::fs::symlink(&outside, escape.join("data/assets")).unwrap();
        entries.push(serde_json::json!(escape.display().to_string()));

        let conf_symlink = workspaces.join("ConfLinkWork");
        std::fs::create_dir_all(conf_symlink.join("conf")).unwrap();
        let outside_conf = base.path().join("outside-conf.json");
        write(
            &outside_conf,
            br#"{"appearance":{},"editor":{},"system":{"kernelVersion":"3.9.0"}}"#,
        );
        std::os::unix::fs::symlink(&outside_conf, conf_symlink.join("conf/conf.json"))
            .unwrap();
        write(&conf_symlink.join("data/assets/a.png"), b"png");
        entries.push(serde_json::json!(conf_symlink.display().to_string()));
    }
    let registry = home.join(".config").join("siyuan").join("workspace.json");
    write(&registry, serde_json::to_string(&entries).unwrap().as_bytes());

    let got = discover_preset_candidates_from_home(&home, FolderPreset::SiYuan).unwrap();
    let names: Vec<&str> = got.iter().map(|candidate| candidate.name.as_str()).collect();
    let expected_names = [
        "AlphaWork",
        "CaseWork",
        "NoKernelOnlyLang",
        "PendingWork",
        "ZetaWork",
    ];
    assert_eq!(names, expected_names);
    assert_eq!(got.len(), expected_names.len());
    for candidate in &got {
        let physical_root = workspaces.join(&candidate.name);
        let expected_root = physical_path_without_verbatim(&physical_root);
        let expected_scan =
            physical_path_without_verbatim(&physical_root.join("data").join("assets"));
        assert_no_verbatim_prefix(&candidate.root);
        assert_no_verbatim_prefix(&candidate.scan_root);
        assert_eq!(candidate.root, expected_root);
        assert_eq!(candidate.scan_root, expected_scan);
        assert!(candidate.scan_root.starts_with(&candidate.root));
        assert!(!candidate.scan_root.ends_with("storage"));
        let expect_pending = matches!(candidate.name.as_str(), "NoKernelOnlyLang" | "PendingWork");
        assert_eq!(
            candidate.needs_confirmation, expect_pending,
            "{} 的确认等级不正确",
            candidate.name
        );
    }
}

#[test]
fn siyuan_registry_missing_empty_and_malformed_cases() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("home");
    let registry = home.join(".config").join("siyuan").join("workspace.json");

    assert!(
        discover_preset_candidates_from_home(&home, FolderPreset::SiYuan)
            .unwrap()
            .is_empty()
    );

    write(&registry, b"{not json");
    assert_eq!(
        discover_preset_candidates_from_home(&home, FolderPreset::SiYuan).unwrap_err(),
        fullfold_core::external_registry::PresetDiscoveryError::Invalid
    );

    write(&registry, br#"{"workspaces":[]}"#);
    assert_eq!(
        discover_preset_candidates_from_home(&home, FolderPreset::SiYuan).unwrap_err(),
        fullfold_core::external_registry::PresetDiscoveryError::Invalid
    );

    write(&registry, b"[]");
    assert!(
        discover_preset_candidates_from_home(&home, FolderPreset::SiYuan)
            .unwrap()
            .is_empty()
    );
    write(&registry, br#"[1, null, "", "relative/path"]"#);
    assert!(
        discover_preset_candidates_from_home(&home, FolderPreset::SiYuan)
            .unwrap()
            .is_empty()
    );

    let unreadable = base.path().join("unreadable-home");
    let bad_registry = unreadable.join(".config/siyuan/workspace.json");
    std::fs::create_dir_all(&bad_registry).unwrap();
    assert_eq!(
        discover_preset_candidates_from_home(&unreadable, FolderPreset::SiYuan).unwrap_err(),
        fullfold_core::external_registry::PresetDiscoveryError::Unreadable
    );
}
