//! 外部仓库四类本地目录挂载/扫描/断开全过程与云同步隔离回归：
//! 走真实内部图库 + 真实同步引擎（初始推送后）与真实外部目录扫描、索引缓存、外部搜索索引、
//! 断开重连，断言同步状态、断点进度、本地变更与远端 head 前后完全一致。

use std::collections::BTreeMap;
use std::path::Path;

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_presets::{
    FolderPreset, count_preset_dir, scan_preset_dir, validate_preset_dir, validate_scan_root,
};
use fullfold_core::external_search::{ExternalSearchIndex, ExternalSearchSource};
use fullfold_core::external_tags::{ExternalTagStore, source_id_for_root};
use fullfold_core::sync::*;
use fullfold_core::{Backend, Fullfold, ImportSource};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use sha2::{Digest, Sha256};

fn png_bytes(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(4 * 4 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 4, 4, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    len: u64,
    mtime_ns: u128,
    sha256: String,
}

/// 目录快照；`skip` 命中相对路径前缀时跳过（仅用于排除可删重建的缓存目录）。
fn snapshot_tree(root: &Path, skip: &[&str]) -> BTreeMap<String, Entry> {
    let mut out = BTreeMap::new();
    if !root.exists() {
        return out;
    }
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        let rel = entry
            .path()
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if skip.iter().any(|prefix| rel == *prefix || rel.starts_with(&format!("{prefix}/"))) {
            continue;
        }
        let meta = match std::fs::symlink_metadata(entry.path()) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let sha256 = if meta.is_file() {
            format!("{:x}", Sha256::digest(std::fs::read(entry.path()).unwrap_or_default()))
        } else {
            "<dir>".to_string()
        };
        out.insert(
            rel,
            Entry {
                len: meta.len(),
                mtime_ns,
                sha256,
            },
        );
    }
    out
}

#[test]
fn external_mount_scan_disconnect_leaves_sync_state_queue_remote_and_library_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("internal-lib");
    let config_dir = tmp.path().join("config");
    let external = tmp.path().join("external-telegram-saved");
    let now = 1_800_000_000_000_i64;

    // 1) 真实内部图库：导入 1 张内部图片，确保同步引擎有真实可上传内容。
    {
        let backend = Fullfold::open(&library).unwrap();
        let report = backend
            .import(
                vec![ImportSource::Bytes {
                    bytes: png_bytes([10, 20, 30, 255]),
                    filename: "internal.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap();
        assert!(report.failed.is_empty(), "内部导入失败：{:?}", report.failed);
        assert_eq!(report.imported_ids.len(), 1);
    }

    // 2) 真实同步引擎完成首次推送，建立同步状态/基线/断点落盘与远端 head。
    let remote = MemoryRemote::new();
    let engine = SyncEngine::open(&library, &config_dir, "Alice 的电脑").unwrap();
    engine
        .start_sync_scope(SyncScope::default())
        .unwrap();
    let first = engine.sync_once(&remote, now).unwrap();
    assert_eq!(first.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let state_before = engine.load_state().unwrap();
    let progress_before = engine.paths().load_progress().unwrap();
    let remote_head_before = remote.head().expect("首次同步后远端应有 head");
    let put_head_before = remote.put_head_calls();
    let config_before = snapshot_tree(&config_dir, &[]);
    let library_before = snapshot_tree(&library, &[".fullfold/cache"]);
    assert!(state_before.baseline_commit.is_some());
    assert!(state_before.last_head.is_some());

    // 3) 真实外部目录：挂载校验 → 安全扫描 → 计数 → 图库索引缓存 → 外部搜索索引。
    let png = png_bytes([90, 120, 220, 255]);
    std::fs::create_dir_all(external.join("nested")).unwrap();
    std::fs::write(external.join("a.png"), &png).unwrap();
    std::fs::write(external.join("nested/b.mp4"), b"video-bytes").unwrap();
    std::fs::write(external.join("notes.txt"), b"plain").unwrap();
    let source_before = snapshot_tree(&external, &[]);

    let resolved = validate_preset_dir(FolderPreset::Telegram, &external).unwrap();
    assert_eq!(validate_scan_root(FolderPreset::Telegram, &resolved.scan_root).unwrap(), resolved.scan_root);
    let (gallery, _) = scan_preset_dir(FolderPreset::Telegram, &resolved.scan_root, |_| true).unwrap();
    assert_eq!(gallery.total_images, 2);
    assert_eq!(count_preset_dir(FolderPreset::Telegram, &resolved.scan_root).unwrap().0, 2);

    let cache = fullfold_core::meta_dir(&library)
        .join("cache")
        .join("quiet-gallery-telegram.json");
    fullfold_core::quiet_gallery::write_cached_gallery(&cache, &resolved.scan_root, &gallery).unwrap();
    let mut index = ExternalSearchIndex::open(&library).unwrap();
    let store = ExternalTagStore::open(&library).unwrap();
    let search_source = ExternalSearchSource {
        source_id: source_id_for_root(&resolved.scan_root),
        repo_id: "telegram-saved".to_string(),
        repo_name: "Telegram 已另存".to_string(),
        kind: ExternalRepoKind::Telegram,
        root: resolved.scan_root.clone(),
        display_base: resolved.scan_root.clone(),
    };
    assert_eq!(index.sync_source(&search_source, &store).unwrap(), 1, "外部搜索索引只收图片");
    drop(index);

    // 4) 断开（目录移走）→ 扫描/计数/二次校验失败；目录回来后可重新扫描恢复。
    let moved = tmp.path().join("external-moved");
    std::fs::rename(&external, &moved).unwrap();
    assert!(validate_scan_root(FolderPreset::Telegram, &resolved.scan_root).is_err());
    assert!(scan_preset_dir(FolderPreset::Telegram, &resolved.scan_root, |_| true).is_err());
    assert!(count_preset_dir(FolderPreset::Telegram, &resolved.scan_root).is_err());
    std::fs::rename(&moved, &external).unwrap();
    let (again, _) = scan_preset_dir(FolderPreset::Telegram, &resolved.scan_root, |_| true).unwrap();
    assert_eq!(again.total_images, 2);

    // 5) 同步状态/断点/远端/内部库（除可删 cache）完全一致；再次同步仍 UpToDate 且零上传。
    assert_eq!(engine.load_state().unwrap(), state_before, "同步状态必须完全一致");
    assert_eq!(engine.paths().load_progress().unwrap(), progress_before, "同步断点/队列必须完全一致");
    assert_eq!(snapshot_tree(&config_dir, &[]), config_before, "库外同步目录不得有任何变化");
    assert_eq!(
        remote.head().expect("head 仍存在").head,
        remote_head_before.head,
        "远端 head 不得被外部挂载推进"
    );
    assert_eq!(remote.put_head_calls(), put_head_before, "外部挂载不得产生远端提交");
    assert_eq!(
        snapshot_tree(&library, &[".fullfold/cache"]),
        library_before,
        "内部图库条目与库文件不得因外部挂载而变化"
    );
    assert_eq!(snapshot_tree(&external, &[]), source_before, "源目录不得被改动");

    let second = engine.sync_once(&remote, now + 1_000).unwrap();
    assert_eq!(second.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(second.uploaded_objects, 0);
    assert_eq!(second.downloaded_objects, 0);
    assert_eq!(remote.put_head_calls(), put_head_before);
    let state_after = engine.load_state().unwrap();
    assert_eq!(state_after.last_head, state_before.last_head);
    assert_eq!(state_after.baseline_commit, state_before.baseline_commit);
    assert_eq!(state_after.tombstones, state_before.tombstones);
}
