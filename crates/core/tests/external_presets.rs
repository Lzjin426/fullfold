//! 四类本地图片/视频目录预设的集成回归：目录校验、目标目录限定扫描、链接越界护栏、
//! 同物理目录去重、权限/断开恢复与只读无副作用。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fullfold_core::quiet_gallery::strip_verbatim_path;
use fullfold_core::external_presets::{
    FolderPreset, PresetError, ScanGuardStats, count_preset_dir, entry_is_link_boundary,
    normalize_repo_path_key, same_repo_path, scan_preset_dir, validate_preset_dir,
    validate_scan_root,
};
use sha2::{Digest, Sha256};

fn temp_base(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "fullfold_presets_it_{}_{}",
        tag,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn tiny_png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([30, 120, 220, 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

#[cfg(windows)]
fn make_junction(link: &Path, target: &Path) -> bool {
    if let Some(parent) = link.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(unix)]
fn make_junction(link: &Path, target: &Path) -> bool {
    if let Some(parent) = link.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn make_symlink_dir(link: &Path, target: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}

#[cfg(unix)]
fn make_symlink_dir(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

struct SnapshotEntry {
    len: u64,
    mtime_ns: u128,
    sha256: String,
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, SnapshotEntry> {
    let mut out = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        let meta = match std::fs::symlink_metadata(entry.path()) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        let rel = entry
            .path()
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let sha = if meta.is_file() {
            let bytes = std::fs::read(entry.path()).unwrap_or_default();
            format!("{:x}", Sha256::digest(&bytes))
        } else {
            String::from("<dir>")
        };
        out.insert(
            rel,
            SnapshotEntry {
                len: meta.len(),
                mtime_ns,
                sha256: sha,
            },
        );
    }
    out
}

fn assert_snapshot_eq(before: &BTreeMap<String, SnapshotEntry>, after: &BTreeMap<String, SnapshotEntry>) {
    assert_eq!(before.len(), after.len(), "目录清单必须完全一致");
    for (path, old) in before {
        let new = after.get(path).unwrap_or_else(|| panic!("缺少路径：{path}"));
        assert_eq!(old.sha256, new.sha256, "文件内容被改动：{path}");
        assert_eq!(old.len, new.len, "文件大小被改动：{path}");
        assert_eq!(old.mtime_ns, new.mtime_ns, "mtime 被改动：{path}");
    }
}

fn counts(stats: &ScanGuardStats) -> usize {
    stats.skipped_link_total()
}

#[test]
fn four_presets_validate_expected_structure_and_reject_wrong_dirs() {
    let base = temp_base("validate");
    let png = tiny_png();

    // ---- Logseq：库根或 assets 目录均可，必须只认 assets ----
    let vault = base.join("Logseq");
    std::fs::create_dir_all(vault.join("pages")).unwrap();
    std::fs::create_dir_all(vault.join("journals")).unwrap();
    std::fs::create_dir_all(vault.join("logseq")).unwrap();
    write(&vault.join("assets/keep.png"), &png);
    let resolved = validate_preset_dir(FolderPreset::Logseq, &vault).unwrap();
    assert_eq!(
        resolved.scan_root,
        strip_verbatim_path(&std::fs::canonicalize(vault.join("assets")).unwrap())
    );
    let direct = validate_preset_dir(FolderPreset::Logseq, &vault.join("assets")).unwrap();
    assert!(direct.scan_root.ends_with("assets"));

    let no_assets = base.join("LogseqNoAssets");
    std::fs::create_dir_all(no_assets.join("pages")).unwrap();
    assert_eq!(
        validate_preset_dir(FolderPreset::Logseq, &no_assets).unwrap_err(),
        PresetError::LogseqAssetsMissing
    );
    let random_with_assets = base.join("RandomWithAssets");
    std::fs::create_dir_all(random_with_assets.join("assets")).unwrap();
    assert_eq!(
        validate_preset_dir(FolderPreset::Logseq, &random_with_assets).unwrap_err(),
        PresetError::LogseqNotVault
    );
    let random = base.join("Random");
    std::fs::create_dir_all(&random).unwrap();
    assert_eq!(
        validate_preset_dir(FolderPreset::Logseq, &random).unwrap_err(),
        PresetError::LogseqNotVault
    );

    // Logseq 的 assets 若是指向库外的 junction/链接，必须拒绝（不能借库根越界）。
    let evil_vault = base.join("LogseqEvil");
    std::fs::create_dir_all(evil_vault.join("pages")).unwrap();
    let outside = base.join("OutsideVault");
    write(&outside.join("evil.png"), &png);
    let evil_link = evil_vault.join("assets");
    if make_junction(&evil_link, &outside) {
        assert_eq!(
            validate_preset_dir(FolderPreset::Logseq, &evil_vault).unwrap_err(),
            PresetError::SymlinkEscape
        );
    }

    // ---- 思源：工作区 / data / data/assets 均可，storage 与缺 assets 报人话错误 ----
    let ws = base.join("SiYuan");
    write(&ws.join("data/assets/keep.png"), &png);
    std::fs::create_dir_all(ws.join("data/storage")).unwrap();
    std::fs::create_dir_all(ws.join("conf")).unwrap();
    for selected in [&ws, &ws.join("data"), &ws.join("data/assets")] {
        let resolved = validate_preset_dir(FolderPreset::SiYuan, selected).unwrap();
        assert!(resolved.scan_root.ends_with("assets"));
    }
    assert_eq!(
        validate_preset_dir(FolderPreset::SiYuan, &ws.join("data/storage")).unwrap_err(),
        PresetError::SiYuanInternalDir
    );
    let no_assets = base.join("SiYuanNoAssets");
    std::fs::create_dir_all(no_assets.join("data/storage")).unwrap();
    assert_eq!(
        validate_preset_dir(FolderPreset::SiYuan, &no_assets).unwrap_err(),
        PresetError::SiYuanAssetsMissing
    );
    assert_eq!(
        validate_preset_dir(FolderPreset::SiYuan, &random).unwrap_err(),
        PresetError::SiYuanAssetsMissing
    );
    let evil_ws = base.join("SiYuanEvil");
    std::fs::create_dir_all(evil_ws.join("data")).unwrap();
    let evil_link = evil_ws.join("data").join("assets");
    if make_junction(&evil_link, &outside) {
        assert_eq!(
            validate_preset_dir(FolderPreset::SiYuan, &evil_ws).unwrap_err(),
            PresetError::SymlinkEscape
        );
    }

    // ---- 截图目录：任意存在可读目录 ----
    let shots = base.join("Screenshots");
    write(&shots.join("shot.png"), &png);
    assert!(validate_preset_dir(FolderPreset::Screenshots, &shots).is_ok());
    assert_eq!(
        validate_preset_dir(FolderPreset::Screenshots, &base.join("missing")).unwrap_err(),
        PresetError::Missing
    );
    let file = base.join("plain.txt");
    write(&file, b"x");
    assert_eq!(
        validate_preset_dir(FolderPreset::Screenshots, &file).unwrap_err(),
        PresetError::NotDir
    );

    // ---- Telegram 已另存：本地目录可挂，tdata 客户端数据/缓存拒绝 ----
    let saved = base.join("TelegramSaved");
    write(&saved.join("photo.jpg"), &png);
    assert!(validate_preset_dir(FolderPreset::Telegram, &saved).is_ok());
    let client = base.join("Telegram Desktop");
    write(&client.join("tdata/key.bin"), b"secret");
    write(&client.join("photo.png"), &png);
    assert_eq!(
        validate_preset_dir(FolderPreset::Telegram, &client).unwrap_err(),
        PresetError::TelegramClientData
    );
    assert_eq!(
        validate_preset_dir(FolderPreset::Telegram, &client.join("tdata")).unwrap_err(),
        PresetError::TelegramClientData
    );
    let downloads = client.join("Downloads");
    write(&downloads.join("photo.png"), &png);
    assert!(validate_preset_dir(FolderPreset::Telegram, &downloads).is_ok());

    // ---- 通用文件夹同样拒绝 Telegram 客户端数据，但不影响普通目录 ----
    let plain = base.join("PlainFolder");
    write(&plain.join("photo.png"), &png);
    assert!(validate_preset_dir(FolderPreset::Any, &plain).is_ok());
    assert!(validate_preset_dir(FolderPreset::Any, &saved).is_ok());
    // 普通父目录仅直接含 tdata 子目录时仍可挂载，扫描会跳过 tdata。
    assert!(validate_preset_dir(FolderPreset::Any, &client).is_ok());
    assert_eq!(
        validate_preset_dir(FolderPreset::Any, &client.join("tdata")).unwrap_err(),
        PresetError::TelegramClientData
    );
    write(&client.join("tdata/key/photo.png"), &png);
    assert_eq!(
        validate_preset_dir(FolderPreset::Any, &client.join("tdata/key")).unwrap_err(),
        PresetError::TelegramClientData
    );
    assert!(validate_preset_dir(FolderPreset::Any, &downloads).is_ok());
    let plain_canon = strip_verbatim_path(&std::fs::canonicalize(&plain).unwrap());
    let client_canon = strip_verbatim_path(&std::fs::canonicalize(&client).unwrap());
    let tdata_canon = strip_verbatim_path(&std::fs::canonicalize(client.join("tdata")).unwrap());
    assert!(validate_scan_root(FolderPreset::Any, &plain_canon).is_ok());
    assert!(validate_scan_root(FolderPreset::Any, &client_canon).is_ok());
    assert_eq!(
        validate_scan_root(FolderPreset::Any, &tdata_canon).unwrap_err(),
        PresetError::TelegramClientData
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn any_folder_skips_tdata_subdir_and_keeps_ordinary_content() {
    let base = temp_base("any_tdata");
    let png = tiny_png();
    let parent = base.join("GenericLibrary");
    write(&parent.join("tdata/secret.png"), &png);
    write(&parent.join("tdata/key.bin"), b"secret");
    write(&parent.join("photo.png"), &png);
    write(&parent.join("sub/photo2.png"), &png);

    let resolved = validate_preset_dir(FolderPreset::Any, &parent).unwrap();
    let (gallery, stats) = scan_preset_dir(FolderPreset::Any, &resolved.scan_root, |_| true).unwrap();
    let mut rels: Vec<String> = gallery.uncategorized.iter().map(|i| i.rel.clone()).collect();
    rels.sort();
    assert_eq!(rels, vec!["photo.png", "sub/photo2.png"]);
    assert!(!rels.iter().any(|rel| rel.contains("tdata")));
    assert_eq!(stats.skipped_dirs, 1, "tdata 子目录应被跳过并计数");
    let (count, count_stats) = count_preset_dir(FolderPreset::Any, &resolved.scan_root).unwrap();
    assert_eq!(count, 2);
    assert_eq!(count_stats.skipped_dirs, 1);

    // Telegram 旧专用预设不变量保持不变：父目录含 tdata 子目录仍整体拒绝。
    assert_eq!(
        validate_preset_dir(FolderPreset::Telegram, &parent).unwrap_err(),
        PresetError::TelegramClientData
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn scan_only_target_assets_dir_and_skip_hidden_git_node_modules_cache() {
    let base = temp_base("scope");
    let png = tiny_png();

    // ---- Logseq：pages/journals/db 里的图片绝不进入扫描；assets 内隐藏/生成目录也跳过 ----
    let vault = base.join("Logseq");
    write(&vault.join("pages/page.png"), &png);
    write(&vault.join("journals/journal.png"), &png);
    write(&vault.join("db/db.png"), &png);
    write(&vault.join("logseq/cfg.png"), &png);
    write(&vault.join("assets/keep/one.png"), &png);
    write(&vault.join("assets/clip.MP4"), b"video");
    write(&vault.join("assets/.hidden/two.png"), &png);
    write(&vault.join("assets/.git/three.png"), &png);
    write(&vault.join("assets/node_modules/four.png"), &png);
    write(&vault.join("assets/cache/five.png"), &png);
    write(&vault.join("assets/tdata/six.png"), &png);
    write(&vault.join("assets/.DS_Store"), b"x");
    write(&vault.join("assets/notes.txt"), b"x");
    let resolved = validate_preset_dir(FolderPreset::Logseq, &vault).unwrap();
    let (gallery, stats) = scan_preset_dir(FolderPreset::Logseq, &resolved.scan_root, |_| true).unwrap();
    let rels: Vec<&str> = gallery.uncategorized.iter().map(|i| i.rel.as_str()).collect();
    assert_eq!(rels, vec!["clip.MP4", "keep/one.png"]);
    assert_eq!(stats.skipped_dirs, 5, "隐藏/.git/node_modules/cache/tdata 应跳过");
    assert_eq!(counts(&stats), 0);
    let (count, count_stats) = count_preset_dir(FolderPreset::Logseq, &resolved.scan_root).unwrap();
    assert_eq!(count, 2);
    assert_eq!(count_stats.skipped_dirs, 5);

    // ---- 思源：只扫 data/assets，data/storage 与 data/temp 图片绝不进入结果 ----
    let ws = base.join("SiYuan");
    write(&ws.join("data/assets/a.png"), &png);
    write(&ws.join("data/assets/sub/b.jpg"), &png);
    write(&ws.join("data/assets/cache/c.png"), &png);
    write(&ws.join("data/storage/s.png"), &png);
    write(&ws.join("data/temp/t.png"), &png);
    write(&ws.join("conf/conf.png"), &png);
    let resolved = validate_preset_dir(FolderPreset::SiYuan, &ws).unwrap();
    let (gallery, stats) = scan_preset_dir(FolderPreset::SiYuan, &resolved.scan_root, |_| true).unwrap();
    let mut rels: Vec<String> = gallery.uncategorized.iter().map(|i| i.rel.clone()).collect();
    rels.sort();
    assert_eq!(rels, vec!["a.png", "sub/b.jpg"]);
    assert!(stats.skipped_dirs >= 1);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn links_and_junctions_escaping_root_are_skipped_counted_and_never_loop() {
    let base = temp_base("links");
    let png = tiny_png();
    let root = base.join("Shots");
    write(&root.join("ok.png"), &png);
    write(&root.join("sub/inside.png"), &png);

    // 根外秘密目录（不得被扫描）。
    let outside = base.join("Outside");
    write(&outside.join("secret.png"), &png);

    // 根内指向根外的 junction：越界，必须跳过并计数到 skipped_outside_links。
    let escape = root.join("escape");
    let made_escape = make_junction(&escape, &outside);
    // 根内指向根内的 junction：不跟随、不重复、计入 skipped_links。
    let internal = root.join("inside_link");
    let target_inside = root.join("sub");
    let made_internal = make_junction(&internal, &target_inside);
    // 链环：指向根自身的 junction，绝不递归死循环。
    let cycle = root.join("loop");
    let made_cycle = make_junction(&cycle, &root);

    // 负例：未走产品入口的别名路径（/var 等链接祖先或根自身是链接）仍必须被拒绝，
    // 不能为兼容临时目录别名而放宽 validate_scan_root 的链接护栏。
    if root.ancestors().skip(1).any(|anc| {
        std::fs::symlink_metadata(anc).is_ok_and(|meta| meta.file_type().is_symlink())
    }) {
        assert_eq!(
            validate_scan_root(FolderPreset::Screenshots, &root).unwrap_err(),
            PresetError::SymlinkEscape
        );
        assert!(scan_preset_dir(FolderPreset::Screenshots, &root, |_| true).is_err());
        assert!(count_preset_dir(FolderPreset::Screenshots, &root).is_err());
    }
    let alias_parent = base.join("AliasParent");
    if make_junction(&alias_parent, &base) {
        let aliased_root = alias_parent.join("Shots");
        assert_eq!(
            validate_scan_root(FolderPreset::Screenshots, &aliased_root).unwrap_err(),
            PresetError::SymlinkEscape
        );
        assert!(scan_preset_dir(FolderPreset::Screenshots, &aliased_root, |_| true).is_err());
        assert!(count_preset_dir(FolderPreset::Screenshots, &aliased_root).is_err());
    }
    if made_escape {
        assert_eq!(
            validate_scan_root(FolderPreset::Screenshots, &escape).unwrap_err(),
            PresetError::SymlinkEscape
        );
        assert!(scan_preset_dir(FolderPreset::Screenshots, &escape, |_| true).is_err());
        assert!(count_preset_dir(FolderPreset::Screenshots, &escape).is_err());
    }

    // 产品入口先校验并规范化 scan_root，后续扫描/计数都使用返回的 scan_root。
    let resolved = validate_preset_dir(FolderPreset::Screenshots, &root).unwrap();
    let root = resolved.scan_root;

    let (gallery, stats) = scan_preset_dir(FolderPreset::Screenshots, &root, |_| true).unwrap();
    let mut rels: Vec<String> = gallery.uncategorized.iter().map(|i| i.rel.clone()).collect();
    rels.sort();
    assert_eq!(rels, vec!["ok.png", "sub/inside.png"], "只能扫描根内真实普通文件");
    assert!(!rels.iter().any(|r| r.contains("secret")));
    if made_escape {
        assert!(stats.skipped_outside_links >= 1, "越界链接必须计数：{stats:?}");
    }
    if made_internal {
        assert!(stats.skipped_links >= 1, "根内链接不得跟随，须计数：{stats:?}");
    }
    if made_cycle {
        assert!(counts(&stats) >= 2 || stats.skipped_links >= 1);
    }

    // 符号链接（若环境允许创建）同样不跟随。
    let sym = root.join("sym_escape");
    if make_symlink_dir(&sym, &outside) {
        let (gallery, stats) = scan_preset_dir(FolderPreset::Screenshots, &root, |_| true).unwrap();
        assert!(!gallery.uncategorized.iter().any(|i| i.rel.contains("secret")));
        assert!(stats.skipped_outside_links >= 1);
    }

    // 轻量计数走同一套护栏。
    let (count, count_stats) = count_preset_dir(FolderPreset::Screenshots, &root).unwrap();
    assert_eq!(count, 2);
    if made_escape {
        assert!(count_stats.skipped_outside_links >= 1);
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn same_physical_directory_dedupes_across_path_variants() {
    let base = temp_base("dedupe");
    let real = base.join("Shots");
    std::fs::create_dir_all(&real).unwrap();
    let canonical = strip_verbatim_path(&std::fs::canonicalize(&real).unwrap());
    let canonical_text = canonical.display().to_string();
    assert!(!canonical_text.starts_with(r"\\?\"));

    // 同一路径的字符串键稳定。
    assert_eq!(normalize_repo_path_key(&canonical_text), normalize_repo_path_key(&canonical_text));
    assert!(same_repo_path(&canonical_text, &canonical_text));

    // 相对/带 ./ 与 .. 的写法。
    let dotted = format!("{}/./sub/..", canonical_text);
    assert!(same_repo_path(&canonical_text, &dotted));
    // 末尾分隔符。
    assert!(same_repo_path(&canonical_text, &format!("{canonical_text}/")));
    // Windows 下 `\\?\` verbatim 前缀与正斜杠前缀都归一为同一物理路径。
    #[cfg(windows)]
    {
        let verbatim = format!("\\\\?\\{}", canonical_text);
        assert!(same_repo_path(&canonical_text, &verbatim));
        let verbatim_fwd = format!("//?/{}", canonical_text.replace('\\', "/"));
        assert!(same_repo_path(&canonical_text, &verbatim_fwd));
    }

    // Windows 大小写差异与短路径变体。
    #[cfg(windows)]
    {
        assert!(same_repo_path(&canonical_text, &canonical_text.to_ascii_uppercase()));
        assert!(!normalize_repo_path_key(&canonical_text).chars().any(|c| c.is_ascii_uppercase()));
    }

    // Windows 8.3 短路径（环境开启时）与真实长路径解析为同一物理路径。
    #[cfg(windows)]
    {
        let out = std::process::Command::new("cmd")
            .args(["/C", &format!("for %I in (\"{}\") do @echo %~sI", real.display())])
            .output();
        if let Ok(out) = out {
            let short = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !short.is_empty()
                && !short.eq_ignore_ascii_case(&canonical_text)
                && Path::new(&short).exists()
            {
                assert!(same_repo_path(&canonical_text, &short), "8.3 短路径应去重同一目录：{short}");
                assert_eq!(normalize_repo_path_key(&canonical_text), normalize_repo_path_key(&short));
            }
        }
    }
    // UNC verbatim 前缀规范化（不触网，仅校验前缀剥离口径）。
    assert_eq!(
        fullfold_core::quiet_gallery::strip_verbatim_text(r"\\?\UNC\server\share\pic.png"),
        r"\\server\share\pic.png"
    );

    // junction / 符号链接别名与真实目录解析为同一物理路径。
    let alias = base.join("Alias");
    if make_junction(&alias, &real) {
        let alias_text = alias.display().to_string();
        assert!(same_repo_path(&canonical_text, &alias_text));
        assert!(same_repo_path(&alias_text, &canonical_text));
        assert!(same_repo_path(&dotted, &format!("{alias_text}/")));
        assert_eq!(
            normalize_repo_path_key(&alias_text),
            normalize_repo_path_key(&canonical_text)
        );
    }
    #[cfg(not(windows))]
    {
        // POSIX 不把 `\?\` 当作路径前缀：用真实存在的路径覆盖重复分隔符、
        // 尾斜杠与带 ./.. 的物理变体，均应归一到同一目录键。
        assert!(same_repo_path(&canonical_text, &format!("{canonical_text}//")));
        assert!(same_repo_path(
            &canonical_text,
            &format!("{}/./Shots/../Shots", base.display())
        ));
    }

    // 不存在的路径仍能词法归一（防止离线/挂载前大小写或 .. 绕过）。
    let nonexistent = base.join("Ghost");
    let ghost_a = format!("{}/./x/..", nonexistent.display());
    let ghost_b = format!("{}/", nonexistent.display());
    assert!(same_repo_path(&ghost_a, &ghost_b));
    assert!(!same_repo_path(&ghost_a, &canonical_text));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn normalize_repo_path_key_handles_windows_absolute_paths_cross_platform() {
    let win_drive = normalize_repo_path_key(r"\\?\C:\tmp\NotExistingDir\Lib");
    let win_unc = normalize_repo_path_key(r"\\?\UNC\Server\Share\Lib");
    let lower_unc = normalize_repo_path_key(r"\\?\unc\Server\Share\Lib");
    let bare_drive = normalize_repo_path_key(r"C:\Tmp\NotExistingDir\Lib");
    let bare_unc = normalize_repo_path_key(r"\\Server\Share\Lib");
    let drive_root = normalize_repo_path_key(r"\\?\C:\");
    let unc_root = normalize_repo_path_key(r"\\?\UNC\Server\Share\");
    let forward_drive = normalize_repo_path_key("//?/C:/tmp/NotExistingDir/Lib");
    let forward_unc = normalize_repo_path_key("//?/UNC/Server/Share/Lib");

    if cfg!(windows) {
        assert_eq!(win_drive, "c:/tmp/notexistingdir/lib");
        assert_eq!(win_unc, "//server/share/lib");
        assert_eq!(lower_unc, "//server/share/lib");
        assert_eq!(bare_drive, "c:/tmp/notexistingdir/lib");
        assert_eq!(bare_unc, "//server/share/lib");
        assert_eq!(drive_root, "c:/");
        assert_eq!(unc_root, "//server/share");
        assert_eq!(forward_drive, "c:/tmp/notexistingdir/lib");
        assert_eq!(forward_unc, "//server/share/lib");
    } else {
        assert_eq!(win_drive, "C:/tmp/NotExistingDir/Lib");
        assert_eq!(win_unc, "//Server/Share/Lib");
        assert_eq!(lower_unc, "//Server/Share/Lib");
        assert_eq!(bare_drive, "C:/Tmp/NotExistingDir/Lib");
        assert_eq!(bare_unc, "//Server/Share/Lib");
        assert_eq!(drive_root, "C:/");
        assert_eq!(unc_root, "//Server/Share");
        assert_eq!(forward_drive, "C:/tmp/NotExistingDir/Lib");
        assert_eq!(forward_unc, "//Server/Share/Lib");
    }
    assert!(same_repo_path(
        r"\\?\C:\tmp\NotExistingDir\Lib",
        r"C:\tmp\NotExistingDir\Lib"
    ));
    assert!(same_repo_path(
        r"\\?\UNC\Server\Share\Lib",
        r"\\Server\Share\Lib"
    ));

    // 有效 POSIX 相对名仍走本机 canonicalize，不因 Windows 字符串规则被改写。
    #[cfg(not(windows))]
    {
        let rel = "Cargo.toml";
        let expected = strip_verbatim_path(&std::fs::canonicalize(rel).unwrap())
            .to_string_lossy()
            .replace('\\', "/");
        assert_eq!(normalize_repo_path_key(rel), expected);
    }
}

#[cfg(windows)]
fn icacls_deny_read(dir: &Path) -> bool {
    std::process::Command::new("icacls")
        .arg(dir)
        .args(["/deny", "*S-1-1-0:(OI)(CI)(R)"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn icacls_restore(dir: &Path) -> bool {
    std::process::Command::new("icacls")
        .arg(dir)
        .args(["/remove:d", "*S-1-1-0"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

struct PermissionGuard(PathBuf);
impl Drop for PermissionGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let _ = icacls_restore(&self.0);
        }
    }
}

#[test]
fn permission_loss_and_dir_moved_preserve_source_and_recover_after_restore() {
    let base = temp_base("recover");
    let png = tiny_png();
    let dir = base.join("Shots");
    write(&dir.join("one.png"), &png);
    write(&dir.join("sub/two.png"), &png);
    let before = snapshot_tree(&dir);
    let mounted = validate_preset_dir(FolderPreset::Screenshots, &dir).unwrap();

    // 目录移走（模拟外接盘断开/NAS 失联）：校验与扫描失败，恢复后重新可挂载并扫描。
    let moved = base.join("Moved");
    std::fs::rename(&dir, &moved).unwrap();
    assert_eq!(
        validate_preset_dir(FolderPreset::Screenshots, &dir).unwrap_err(),
        PresetError::Missing
    );
    assert!(scan_preset_dir(FolderPreset::Screenshots, &mounted.scan_root, |_| true).is_err());
    std::fs::rename(&moved, &dir).unwrap();
    let resolved = validate_preset_dir(FolderPreset::Screenshots, &dir).unwrap();
    let (gallery, _) = scan_preset_dir(FolderPreset::Screenshots, &resolved.scan_root, |_| true).unwrap();
    assert_eq!(gallery.total_images, 2);
    let after = snapshot_tree(&dir);
    assert_snapshot_eq(&before, &after);

    // 权限丢失（Windows icacls 可恢复）：根不可读时扫描必须报错而非返回空列表。
    #[cfg(windows)]
    {
        let _guard = PermissionGuard(dir.clone());
        if icacls_deny_read(&dir) && std::fs::read_dir(&dir).is_err() {
            let denied = validate_preset_dir(FolderPreset::Screenshots, &dir);
            assert_eq!(denied.unwrap_err(), PresetError::Unreadable);
            let scan = scan_preset_dir(FolderPreset::Screenshots, &resolved.scan_root, |_| true);
            assert!(scan.is_err(), "权限丢失必须报错，不能返回空图库冒充成功");
            assert!(count_preset_dir(FolderPreset::Screenshots, &resolved.scan_root).is_err());
            assert!(icacls_restore(&dir));
            drop(_guard);
            let restored = validate_preset_dir(FolderPreset::Screenshots, &dir).unwrap();
            let (gallery, _) = scan_preset_dir(FolderPreset::Screenshots, &restored.scan_root, |_| true).unwrap();
            assert_eq!(gallery.total_images, 2, "权限恢复后应重新扫描出全部图片");
        } else {
            let _ = icacls_restore(&dir);
            eprintln!("跳过权限断言：本环境 icacls 拒绝访问未生效");
        }
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn scan_mount_and_disconnect_are_strictly_readonly_and_leave_no_internal_or_sync_files() {
    let base = temp_base("readonly");
    let png = tiny_png();
    let source = base.join("Source");
    write(&source.join("a.png"), &png);
    write(&source.join("nested/b.mp4"), b"video-bytes");
    write(&source.join("meta.json"), b"{\"x\":1}");
    let source_before = snapshot_tree(&source);

    // 模拟内部图库目录：挂载/扫描/断开全程不得把外部文件收进图库，也不得产生同步/索引文件。
    let library = base.join("Library");
    std::fs::create_dir_all(&library).unwrap();
    let library_before = snapshot_tree(&library);

    let resolved = validate_preset_dir(FolderPreset::Telegram, &source).unwrap();
    let (gallery, stats) = scan_preset_dir(FolderPreset::Telegram, &resolved.scan_root, |_| true).unwrap();
    assert_eq!(gallery.total_images, 2);
    assert_eq!(count_preset_dir(FolderPreset::Telegram, &resolved.scan_root).unwrap().0, 2);
    assert_eq!(counts(&stats), 0);
    // 反复校验/扫描（模拟重复打开、刷新、断开重连）也不得写入源目录。
    for _ in 0..3 {
        let _ = validate_preset_dir(FolderPreset::Telegram, &source).unwrap();
        let _ = scan_preset_dir(FolderPreset::Telegram, &resolved.scan_root, |_| true).unwrap();
        let _ = count_preset_dir(FolderPreset::Telegram, &resolved.scan_root).unwrap();
    }

    let source_after = snapshot_tree(&source);
    assert_snapshot_eq(&source_before, &source_after);
    assert!(!source.join(".fullfold").exists());
    assert!(!source.join("item.json").exists());
    assert!(!source.join("library.json").exists());
    assert!(!source.join("sync").exists());
    // 内部图库/同步状态目录全程零变化：外部来源绝不自动导入或进入上传队列。
    let library_after = snapshot_tree(&library);
    assert_snapshot_eq(&library_before, &library_after);
    assert!(!library.join(".fullfold").exists());
    assert!(!library.join("item.json").exists());

    // 图库索引缓存写在内部图库可删缓存目录，不写源目录；离线冷启动可据此恢复列表。
    let cache = library.join("cache/quiet-gallery-preset.json");
    fullfold_core::quiet_gallery::write_cached_gallery(&cache, &resolved.scan_root, &gallery).unwrap();
    let (cached_root, cached) = fullfold_core::quiet_gallery::load_cached_gallery(&cache, &resolved.scan_root)
        .expect("落盘缓存应可离线读回");
    assert_eq!(cached_root, resolved.scan_root);
    assert_eq!(cached.total_images, 2);
    assert_snapshot_eq(&source_before, &snapshot_tree(&source));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn root_internal_junctions_to_vault_or_siblings_are_rejected() {
    let base = temp_base("root_internal");
    let png = tiny_png();

    // Logseq: assets -> 库根自身（整库）。
    let self_vault = base.join("LogseqSelf");
    write(&self_vault.join("pages/page.png"), &png);
    write(&self_vault.join("journals/day.png"), &png);
    std::fs::create_dir_all(self_vault.join("logseq")).unwrap();
    if make_junction(&self_vault.join("assets"), &self_vault) {
        assert_eq!(
            validate_preset_dir(FolderPreset::Logseq, &self_vault).unwrap_err(),
            PresetError::SymlinkEscape
        );
    }

    // Logseq: assets -> 库内兄弟 pages（会扫到 pages 图片）。
    let sibling_vault = base.join("LogseqSibling");
    write(&sibling_vault.join("pages/page.png"), &png);
    std::fs::create_dir_all(sibling_vault.join("journals")).unwrap();
    std::fs::create_dir_all(sibling_vault.join("logseq")).unwrap();
    if make_junction(&sibling_vault.join("assets"), &sibling_vault.join("pages")) {
        let err = validate_preset_dir(FolderPreset::Logseq, &sibling_vault).unwrap_err();
        assert_eq!(err, PresetError::SymlinkEscape);
    }

    // 思源: data/assets -> data（整段 data）。
    let data_self = base.join("SiYuanSelf");
    write(&data_self.join("data/storage/secret.png"), &png);
    if make_junction(&data_self.join("data").join("assets"), &data_self.join("data")) {
        let err = validate_preset_dir(FolderPreset::SiYuan, &data_self).unwrap_err();
        assert_eq!(err, PresetError::SymlinkEscape);
    }

    // 思源: data/assets -> data/storage（内部数据）。
    let data_storage = base.join("SiYuanStorage");
    write(&data_storage.join("data/storage/secret.png"), &png);
    if make_junction(
        &data_storage.join("data").join("assets"),
        &data_storage.join("data").join("storage"),
    ) {
        let err = validate_preset_dir(FolderPreset::SiYuan, &data_storage).unwrap_err();
        assert_eq!(err, PresetError::SymlinkEscape);
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn toctou_scan_root_replaced_with_junction_is_rejected_by_scan_and_count() {
    let base = temp_base("toctou");
    let png = tiny_png();
    let vault = base.join("Logseq");
    write(&vault.join("pages/page.png"), &png);
    std::fs::create_dir_all(vault.join("journals")).unwrap();
    std::fs::create_dir_all(vault.join("logseq")).unwrap();
    write(&vault.join("assets/ok.png"), &png);
    let resolved = validate_preset_dir(FolderPreset::Logseq, &vault).unwrap();
    assert_eq!(
        validate_scan_root(FolderPreset::Logseq, &resolved.scan_root).unwrap(),
        resolved.scan_root
    );

    // 挂载后把真实 assets 目录替换成指向库根自身/兄弟 pages 的 junction。
    std::fs::remove_dir_all(&vault.join("assets")).unwrap();
    if make_junction(&vault.join("assets"), &vault) {
        assert_eq!(
            validate_scan_root(FolderPreset::Logseq, &resolved.scan_root).unwrap_err(),
            PresetError::SymlinkEscape
        );
        assert!(scan_preset_dir(FolderPreset::Logseq, &resolved.scan_root, |_| true).is_err());
        assert!(count_preset_dir(FolderPreset::Logseq, &resolved.scan_root).is_err());
    }

    // 思源 data/assets 被替换为指向 data/storage 的 junction。
    let ws = base.join("SiYuan");
    write(&ws.join("data/assets/ok.png"), &png);
    write(&ws.join("data/storage/secret.png"), &png);
    let resolved = validate_preset_dir(FolderPreset::SiYuan, &ws).unwrap();
    std::fs::remove_dir_all(&ws.join("data").join("assets")).unwrap();
    if make_junction(
        &ws.join("data").join("assets"),
        &ws.join("data").join("storage"),
    ) {
        assert_eq!(
            validate_scan_root(FolderPreset::SiYuan, &resolved.scan_root).unwrap_err(),
            PresetError::SymlinkEscape
        );
        assert!(scan_preset_dir(FolderPreset::SiYuan, &resolved.scan_root, |_| true).is_err());
        assert!(count_preset_dir(FolderPreset::SiYuan, &resolved.scan_root).is_err());
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn root_entry_is_exempt_from_link_boundary_filter_for_search_and_scan() {
    let base = temp_base("root_entry");
    let real = base.join("Shots");
    write(&real.join("a.png"), b"x");
    let link = base.join("ShotsLink");
    if make_junction(&link, &real) {
        // 根条目（depth 0）不按链接边界拦截；根内链接仍按边界拦截（口径与扫描一致）。
        let root_entry = walkdir::WalkDir::new(&link)
            .follow_links(false)
            .max_depth(1)
            .into_iter()
            .flatten()
            .find(|entry| entry.depth() == 0)
            .expect("根条目");
        assert!(!entry_is_link_boundary(&root_entry));
        let inside = base.join("WithLink");
        std::fs::create_dir_all(&inside).unwrap();
        let inside_link = inside.join("child_link");
        if make_junction(&inside_link, &real) {
            let child = walkdir::WalkDir::new(&inside)
                .follow_links(false)
                .max_depth(1)
                .into_iter()
                .flatten()
                .find(|entry| entry.path() == inside_link)
                .expect("子条目");
            assert!(entry_is_link_boundary(&child));
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}
