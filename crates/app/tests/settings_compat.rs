//! `fullfold_core::config` 与 `settings.json` 跨版本兼容集成测试（自原 `app/src/settings.rs` 迁出）。

#![cfg(not(target_family = "wasm"))]

use std::fs;

use fullfold_core::config::edition::Edition;
use fullfold_core::config::paths::{legacy_settings_path, settings_path_for};
use fullfold_core::config::settings::{
    load_from, parse_settings_json, save_to, AppSettings, QuietRepoSettings,
};
use fullfold_core::Sort;

#[test]
fn dev_and_release_resolve_different_settings_files() {
    let dev = settings_path_for(Edition::Dev.app_dir()).expect("开发版应能解析设置路径");
    let release = settings_path_for(Edition::Release.app_dir()).expect("正式版应能解析设置路径");
    assert_ne!(dev, release);
    assert!(
        dev.ends_with("fullfold-dev/settings.json")
            || dev.ends_with("fullfold-dev\\settings.json")
    );
    assert!(
        release.ends_with("fullfold/settings.json") || release.ends_with("fullfold\\settings.json")
    );
    assert_ne!(dev.parent(), release.parent());
    assert!(!dev.starts_with(release.parent().expect("正式版目录应存在")));
}

#[test]
fn legacy_tuxia_config_is_only_read_by_release() {
    let legacy = legacy_settings_path(Edition::Release).expect("正式版应保留旧目录迁移");
    assert!(
        legacy.ends_with("tuxia/settings.json") || legacy.ends_with("tuxia\\settings.json")
    );
    assert_eq!(legacy_settings_path(Edition::Dev), None);
}

#[test]
fn save_and_load_roundtrip_with_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let mut s = AppSettings::default();
    s.remember("/Users/alice/Pictures/灵感 图库");
    s.remember("/Users/alice/Desktop/last");
    s.theme = "dark".into();
    s.view_mode = "rows".into();
    s.tile_scale = 260;
    s.sidebar_width = 250;
    s.clip_feed_width = 380;
    s.quiet_include_highlights = false;
    s.quiet_repos = vec![
        QuietRepoSettings {
            name: "doc".into(),
            path: "/Users/alice/Documents/Quiet.md".into(),
            color: Some("#3B82F6".into()),
            kind: fullfold_core::config::settings::ExternalRepoKind::Quiet,
            cached_item_count: Some(128),
        },
        QuietRepoSettings {
            name: "work".into(),
            path: "/Users/alice/Documents/工作 库".into(),
            color: None,
            kind: fullfold_core::config::settings::ExternalRepoKind::Obsidian,
            cached_item_count: None,
        },
        QuietRepoSettings {
            name: "Eagle 素材".into(),
            path: "/Users/alice/Documents/素材.library".into(),
            color: None,
            kind: fullfold_core::config::settings::ExternalRepoKind::Eagle,
            cached_item_count: None,
        },
    ];
    save_to(&file, &s).expect("写入 settings.json 失败");

    let loaded = load_from(&file);
    assert_eq!(loaded, s);
    let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
    assert!(raw.contains("\"quiet_repos\":["));
    assert!(raw.contains("\"kind\":\"eagle\""));
    assert!(raw.contains("\"path\":\"/Users/alice/Documents/素材.library\""));
    assert!(!raw.contains("quiet_gallery_path"));
}

#[test]
fn legacy_quiet_gallery_path_migrates_to_one_repo() {
    let text = r#"{"recent":[],"last":"/tmp/lib","theme":"light","space":"gallery","view_mode":"waterfall","tile_scale":215,"reader_font_size":15,"reader_line_height":175,"reader_width":"medium","sidebar_width":224,"clip_feed_width":336,"quiet_library":null,"quiet_folder":null,"quiet_gallery_path":"/Users/alice/Documents/Quiet.md","quiet_include_highlights":true}"#;
    let s = parse_settings_json(text);
    assert_eq!(s.quiet_repos.len(), 1);
    assert_eq!(s.quiet_repos[0].name, "Quiet.md");
    assert_eq!(s.quiet_repos[0].path, "/Users/alice/Documents/Quiet.md");

    let both = r#"{"quiet_repos":[{"name":"doc","path":"/tmp/doc"}],"quiet_gallery_path":"/tmp/old"}"#;
    let s = parse_settings_json(both);
    assert_eq!(s.quiet_repos.len(), 1);
    assert_eq!(s.quiet_repos[0].name, "doc");

    let broken = r#"{"quiet_repos":[{"name":"x"},{"name":"ok","path":"/tmp/ok"}]}"#;
    let s = parse_settings_json(broken);
    assert_eq!(s.quiet_repos.len(), 1);
    assert_eq!(s.quiet_repos[0].name, "ok");
}

#[test]
fn reader_font_indent_and_inspector_preferences_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let mut s = AppSettings::default();
    s.reader_font = "kai".into();
    s.reader_indent = true;
    s.gallery_inspector_open = false;
    s.clips_inspector_open = true;
    s.last_seen_version = Some("0.0.2".into());
    s.extension_prompted = Some("0.2.1|chrome=0.2.0".into());
    s.translucent_glass = false;
    s.auto_check_updates = false;
    s.update_checked_at = Some(1_777_000_000);
    s.cli_enabled = true;
    s.set_sort(Sort::TitleDesc);
    s.sidebar_collapsed = true;
    save_to(&file, &s).unwrap();

    let loaded = load_from(&file);
    assert_eq!(loaded, s);
    assert_eq!(loaded.sort_value(), Sort::TitleDesc);

    // 未知排序、未知字体与超界值安全回退。
    let fallback = parse_settings_json(
        r#"{"recent":[],"sort":"最近添加","reader_font":"bogus","reader_font_size":99,"reader_line_height":999}"#,
    );
    assert_eq!(fallback.sort_value(), Sort::AddedDesc);
    assert_eq!(fallback.reader_font, "system");
    assert_eq!(fallback.reader_font_size, 22);
    assert_eq!(fallback.reader_line_height, 215);
}

#[test]
fn fresh_install_global_capture_is_off_while_legacy_and_explicit_values_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("settings.json");
    assert!(
        !load_from(&missing).global_capture_hotkey,
        "全新无配置默认关闭全局快捷粘贴"
    );
    let fresh = AppSettings::default();
    assert!(!fresh.global_capture_hotkey);

    // 升级前落盘的合法旧配置没有字段：沿用历史默认开启。
    let legacy = dir.path().join("legacy.json");
    fs::write(
        &legacy,
        r#"{"recent":["/tmp/lib"],"last":"/tmp/lib","theme":"dark","space":"clips","view_mode":"waterfall"}"#,
    )
    .unwrap();
    assert!(load_from(&legacy).global_capture_hotkey);
    assert_eq!(load_from(&legacy).theme, "dark");

    // 显式开/关照读并跨保存/重启保持。
    for value in [false, true] {
        let file = dir.path().join(format!("explicit-{value}.json"));
        fs::write(&file, format!(r#"{{"global_capture_hotkey":{value}}}"#)).unwrap();
        assert_eq!(load_from(&file).global_capture_hotkey, value);
        let loaded = load_from(&file);
        save_to(&file, &loaded).unwrap();
        assert_eq!(load_from(&file).global_capture_hotkey, value);
    }

    // 宽容解析保留显式值与缺失字段的旧默认；整份损坏安全回退关闭。
    let lenient_off = parse_settings_json(r#"{"cli_enabled":"bad","global_capture_hotkey":false}"#);
    assert!(!lenient_off.global_capture_hotkey);
    let lenient_old = parse_settings_json(r#"{"cli_enabled":"bad","theme":"dark"}"#);
    assert!(lenient_old.global_capture_hotkey);
    assert_eq!(lenient_old.theme, "dark");
    let corrupt = dir.path().join("corrupt.json");
    fs::write(&corrupt, "{ not valid json").unwrap();
    assert!(!load_from(&corrupt).global_capture_hotkey);
}
