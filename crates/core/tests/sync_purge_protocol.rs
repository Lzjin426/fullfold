//! 协议 v2 精确清空回归：仅使用隔离临时图库与本机目录远端，不访问真实云或用户库。

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fullfold_core::sync::{
    ChangeBody, LocalDirStorage, RemoteBatch, SYNC_PROTOCOL_V1, SYNC_PROTOCOL_V2, SyncStorage,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    CloudSyncAction, Filter, Fullfold, ImportSource, Patch, Sort,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use sha2::{Digest, Sha256};

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(10, 10);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 7),
            seed.wrapping_add(y as u8 * 11),
            140,
            255,
        ]);
    }
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn article_payload(markdown: &str, seed: u8, title: &str) -> CapturePayload {
    let inline = png_bytes(seed);
    let cover = png_bytes(seed.wrapping_add(1));
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/purge-protocol".to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", base64_encode(&inline))),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", base64_encode(&cover))),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<!doctype html><html><body><p>{markdown}</p></body></html>"),
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
        }),
        tags: vec!["purge-test".to_string()],
        note: "purge".to_string(),
        ..Default::default()
    }
}

fn open_v2_devices(root: &Path, count: usize) -> Vec<Fullfold> {
    let base = root.join("lib_0");
    let mut libs = vec![Fullfold::open_with_sync_install_id(&base, "install-purge-0").unwrap()];
    for idx in 1..count {
        let dir = root.join(format!("lib_{idx}"));
        fs::create_dir_all(dir.join(".fullfold")).unwrap();
        fs::copy(
            base.join(".fullfold/library.json"),
            dir.join(".fullfold/library.json"),
        )
        .unwrap();
        libs.push(
            Fullfold::open_with_sync_install_id(
                &dir,
                &format!("install-purge-{idx}"),
            )
            .unwrap(),
        );
    }
    for lib in &libs {
        let status = lib
            .sync_enable_with_protocol(SYNC_PROTOCOL_V2)
            .unwrap();
        assert!(status.enabled);
    }
    libs
}

fn run_production_sync(lib: &Fullfold, remote: &LocalDirStorage) {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run_with_storage(
        remote,
        CloudSyncAction::SyncNow,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
}

fn state_protocol(lib: &Fullfold) -> u32 {
    let conn = rusqlite::Connection::open(lib.info().root.join(".fullfold/sync/state.db")).unwrap();
    conn.query_row(
        "SELECT value FROM meta WHERE key = 'protocol'",
        [],
        |row| row.get::<_, String>(0),
    )
    .unwrap()
    .parse()
    .unwrap()
}

fn mark_dirty(lib: &Fullfold, id: &str) {
    let conn = rusqlite::Connection::open(lib.info().root.join(".fullfold/sync/state.db")).unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)",
        [id],
    )
    .unwrap();
}

fn item_dir_of(lib: &Fullfold, id: &str) -> PathBuf {
    let doc = lib.article(&id.to_string()).unwrap();
    let mut dir = doc.markdown_path.parent().unwrap().to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir.parent().unwrap().to_path_buf();
    }
    dir
}

fn latest_batch(remote: &LocalDirStorage, device_id: &str) -> RemoteBatch {
    let progress: serde_json::Value = serde_json::from_slice(
        &remote
            .get(&format!("devices/{device_id}/progress.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let seq = progress["latest_seq"].as_u64().unwrap();
    serde_json::from_slice(
        &remote
            .get(&format!("batches/{device_id}/{seq}.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn collect_manifests(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_manifests(&path, out);
        } else if path.file_name().and_then(|name| name.to_str()) == Some("manifest.json") {
            out.push(path);
        }
    }
}

fn conflict_manifests(lib: &Fullfold) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_manifests(
        &lib.info().root.join(".fullfold/sync/purge-conflicts"),
        &mut out,
    );
    out
}

fn files_tree(lib: &Fullfold, id: &str) -> BTreeMap<String, Vec<u8>> {
    let root = item_dir_of(lib, id).join("files");
    let mut out = BTreeMap::new();
    fn walk(root: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(current).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(format!("files/{rel}"), fs::read(&path).unwrap());
            }
        }
    }
    walk(&root, &root, &mut out);
    out
}

#[test]
fn protocol_v2_is_explicit_and_v1_libraries_stay_v1_and_reject_cross_version() {
    let root = tempfile::tempdir().unwrap();

    // 1) 既有 v1 库：默认启用、推送、拉取、清空都保持协议 1。
    let remote_v1 = LocalDirStorage::new(root.path().join("remote-v1"));
    let a = Fullfold::open_with_sync_install_id(
        root.path().join("v1-a"),
        "install-v1-a",
    )
    .unwrap();
    let a_status = a.sync_enable().unwrap();
    assert!(a_status.enabled);
    assert_eq!(state_protocol(&a), SYNC_PROTOCOL_V1);
    let id = a
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(1),
                filename: "v1.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone();
    a.sync_push(&remote_v1).unwrap();
    let header_v1: serde_json::Value =
        serde_json::from_slice(&remote_v1.get("library.json").unwrap().unwrap()).unwrap();
    assert_eq!(header_v1["protocol"], SYNC_PROTOCOL_V1);
    let b = Fullfold::open_with_sync_install_id(
        root.path().join("v1-b"),
        "install-v1-b",
    )
    .unwrap();
    b.sync_join(&remote_v1).unwrap();
    assert_eq!(state_protocol(&b), SYNC_PROTOCOL_V1);
    b.sync_pull(&remote_v1).unwrap();
    let before_purge_keys = remote_v1.list("batches/").unwrap();
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote_v1).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    // v1 清空不产生远端 Purge 批次。
    assert_eq!(a.sync_push(&remote_v1).unwrap().seq, None);
    assert!(
        !remote_v1
            .list("batches/")
            .unwrap()
            .iter()
            .any(|key| key.contains("/3.json")),
        "v1 不应因本机清空新增第 3 批"
    );
    assert!(remote_v1.list("batches/").unwrap().len() >= before_purge_keys.len());
    let _ = b.sync_pull(&remote_v1).unwrap();
    assert!(b.trash_snapshot().unwrap().contains_key(&id));
    // 对既有 v1 库显式请求 v2：不得静默升级。
    let still = a.sync_enable_with_protocol(SYNC_PROTOCOL_V2).unwrap();
    assert!(still.enabled);
    assert_eq!(state_protocol(&a), SYNC_PROTOCOL_V1);
    let header_after: serde_json::Value =
        serde_json::from_slice(&remote_v1.get("library.json").unwrap().unwrap()).unwrap();
    assert_eq!(header_after["protocol"], SYNC_PROTOCOL_V1);

    // 2) 显式 v2 新库：库头、批次、进度均为 2；新空库加入沿用远端版本 2。
    let remote_v2 = LocalDirStorage::new(root.path().join("remote-v2"));
    let c = Fullfold::open_with_sync_install_id(
        root.path().join("v2-c"),
        "install-v2-c",
    )
    .unwrap();
    c.sync_enable_with_protocol(SYNC_PROTOCOL_V2).unwrap();
    assert_eq!(state_protocol(&c), SYNC_PROTOCOL_V2);
    let c_id = c
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(2),
                filename: "v2.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone();
    c.sync_push(&remote_v2).unwrap();
    let header_v2: serde_json::Value =
        serde_json::from_slice(&remote_v2.get("library.json").unwrap().unwrap()).unwrap();
    assert_eq!(header_v2["protocol"], SYNC_PROTOCOL_V2);
    let c_device = c.sync_status().unwrap().device_id.unwrap();
    let batch_v2 = latest_batch(&remote_v2, &c_device);
    assert_eq!(batch_v2.protocol, SYNC_PROTOCOL_V2);
    let progress_v2: serde_json::Value = serde_json::from_slice(
        &remote_v2
            .get(&format!("devices/{c_device}/progress.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(progress_v2["protocol"], SYNC_PROTOCOL_V2);

    let d = Fullfold::open_with_sync_install_id(
        root.path().join("v2-d"),
        "install-v2-d",
    )
    .unwrap();
    d.sync_join(&remote_v2).unwrap();
    assert_eq!(state_protocol(&d), SYNC_PROTOCOL_V2);
    assert_eq!(d.sync_pull(&remote_v2).unwrap().items_created, 1);
    d.patch(
        &c_id,
        &Patch {
            title: Some("D 改标题".into()),
            ..Default::default()
        },
    )
    .unwrap();
    d.sync_push(&remote_v2).unwrap();
    let d_device = d.sync_status().unwrap().device_id.unwrap();
    assert_eq!(latest_batch(&remote_v2, &d_device).protocol, SYNC_PROTOCOL_V2);
    let c_library_id = c.info().id.clone();

    // 3) 旧 v1 本地库面对 v2 远端：明确拒绝，不写任何批次或库头。
    let v1_old = root.path().join("v1-old-facing-v2");
    fs::create_dir_all(v1_old.join(".fullfold")).unwrap();
    fs::copy(
        root.path().join("v2-c/.fullfold/library.json"),
        v1_old.join(".fullfold/library.json"),
    )
    .unwrap();
    let old = Fullfold::open_with_sync_install_id(&v1_old, "install-v1-old").unwrap();
    assert_eq!(old.info().id, c_library_id);
    old.sync_enable().unwrap();
    assert_eq!(state_protocol(&old), SYNC_PROTOCOL_V1);
    let keys_before = remote_v2.list("").unwrap();
    let err = old.sync_pull(&remote_v2).unwrap_err().to_string();
    assert!(err.contains("协议"), "{err}");
    assert!(err.contains("不一致") || err.contains("过高"), "{err}");
    let push_err = old.sync_push(&remote_v2).unwrap_err().to_string();
    assert!(push_err.contains("协议"), "{push_err}");
    assert_eq!(remote_v2.list("").unwrap(), keys_before);

    // 4) 显式 v2 本地库面对 v1 远端：任何同步前拒绝，不把 v2 批次写进 v1 库。
    let v2_facing_v1 = root.path().join("v2-facing-v1");
    fs::create_dir_all(v2_facing_v1.join(".fullfold")).unwrap();
    let v1_source = Fullfold::open_with_sync_install_id(
        root.path().join("v1-source-id"),
        "install-v1-source-id",
    )
    .unwrap();
    let _ = v1_source;
    // 使用与 v1 远端相同库 ID 的全新本地目录显式启用 v2。
    fs::copy(
        root.path().join("v1-a/.fullfold/library.json"),
        v2_facing_v1.join(".fullfold/library.json"),
    )
    .unwrap();
    let rebel = Fullfold::open_with_sync_install_id(&v2_facing_v1, "install-v2-rebel").unwrap();
    rebel.sync_enable_with_protocol(SYNC_PROTOCOL_V2).unwrap();
    rebel
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(3),
                filename: "rebel.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap();
    let v1_keys = remote_v1.list("").unwrap();
    let err = rebel.sync_push(&remote_v1).unwrap_err().to_string();
    assert!(err.contains("协议"), "{err}");
    let err = rebel.sync_pull(&remote_v1).unwrap_err().to_string();
    assert!(err.contains("协议"), "{err}");
    assert_eq!(remote_v1.list("").unwrap(), v1_keys);
    let header_check: serde_json::Value =
        serde_json::from_slice(&remote_v1.get("library.json").unwrap().unwrap()).unwrap();
    assert_eq!(header_check["protocol"], SYNC_PROTOCOL_V1);
}

fn run_exact_purge_both_directions(purge_side: usize) {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let (d0, d1) = (&devices[0], &devices[1]);
    let article_id = d0
        .save_capture(&article_payload("# 共用初版\n\n两侧同步。", 10, "清空条目"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let other_id = d0
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(4),
                filename: "other.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone();
    d0.sync_push(&remote).unwrap();
    d1.sync_pull(&remote).unwrap();
    assert!(d1.item(&article_id).is_ok());
    assert!(d1.item(&other_id).is_ok());

    let (purge, offline) = if purge_side == 0 { (d0, d1) } else { (d1, d0) };
    let purge_device = purge.info().id;
    let _ = purge_device;

    // 清空端先移入回收站并发布普通删除。
    purge.trash(std::slice::from_ref(&article_id)).unwrap();
    purge.sync_push(&remote).unwrap();

    // 离线端不知道回收站变化：改标题/正文/图片，并把另一个条目 B 移入回收站。
    offline
        .patch(
            &article_id,
            &Patch {
                title: Some("离线端改过的标题".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let offline_dir = item_dir_of(offline, &article_id);
    let inline_path = files_tree(offline, &article_id)
        .keys()
        .find(|path| path.starts_with("files/inline/"))
        .cloned()
        .unwrap();
    let new_body = "# 离线端改过的正文\n\n与图片配对。\n".as_bytes().to_vec();
    let new_image = png_bytes(99);
    fs::write(offline_dir.join("files/content.md"), &new_body).unwrap();
    fs::write(offline_dir.join(&inline_path), &new_image).unwrap();
    mark_dirty(offline, &article_id);
    offline.trash(std::slice::from_ref(&other_id)).unwrap();

    // 清空端清空回收站：只记录并发布本次精确 ID 集 {article_id}。
    assert_eq!(
        purge.empty_trash().unwrap(),
        vec![article_id.clone()]
    );
    purge.sync_push(&remote).unwrap();
    let purge_device_id = purge.sync_status().unwrap().device_id.unwrap();
    let purge_batch = latest_batch(&remote, &purge_device_id);
    assert_eq!(purge_batch.protocol, SYNC_PROTOCOL_V2);
    let purge_change = purge_batch
        .changes
        .iter()
        .find(|change| matches!(change.body, ChangeBody::Purge { .. }))
        .expect("清空端应发布 Purge 批次");
    let ChangeBody::Purge {
        operation_id,
        item_ids,
    } = &purge_change.body
    else {
        unreachable!()
    };
    assert_eq!(operation_id, &purge_change.change_id);
    assert_eq!(item_ids, &vec![article_id.clone()]);
    assert!(!item_ids.contains(&other_id));

    // 离线端按生产先收后发：收到清空前先保存本机未同步稿，B 的回收站状态保留。
    run_production_sync(offline, &remote);
    run_production_sync(purge, &remote);

    for lib in [purge, offline] {
        assert!(lib.item(&article_id).is_err(), "被清空条目不得复活");
        let trash = lib.trash_snapshot().unwrap();
        assert!(!trash.contains_key(&article_id), "两端回收站都不应有 A");
        assert!(trash.contains_key(&other_id), "B 应保留在两端回收站");
    }

    // 离线端推给对端的批次只包含 B 的回收站变更，不包含已清空的 A。
    let offline_device_id = offline.sync_status().unwrap().device_id.unwrap();
    let offline_batch = latest_batch(&remote, &offline_device_id);
    assert!(
        offline_batch
            .changes
            .iter()
            .all(|change| change.item_id != article_id),
        "A 的旧修改不得继续推送复活"
    );
    let moved_other = offline_batch
        .changes
        .iter()
        .find(|change| change.item_id == other_id)
        .expect("B 的移入回收站应正常上传");
    assert!(matches!(
        &moved_other.body,
        ChangeBody::Update { fields, .. }
            if fields.deleted_at.as_ref().is_some_and(|value| value.value.is_some())
    ));

    // 冲突稿稳定路径只生成一份，包含离线端修改时的标题、正文与图片。
    let manifests = conflict_manifests(offline);
    assert_eq!(manifests.len(), 1, "每个操作/条目只生成一份冲突稿：{manifests:?}");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifests[0]).unwrap()).unwrap();
    assert_eq!(manifest["operation_id"], purge_change.change_id.as_str());
    assert_eq!(manifest["item_id"], article_id.as_str());
    let draft_dir = manifests[0].parent().unwrap();
    assert_eq!(fs::read(draft_dir.join("files/content.md")).unwrap(), new_body);
    assert_eq!(fs::read(draft_dir.join(&inline_path)).unwrap(), new_image);
    let draft_item: serde_json::Value =
        serde_json::from_slice(&fs::read(draft_dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(draft_item["title"], "离线端改过的标题");
    let listed: Vec<&str> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["path"].as_str())
        .collect();
    assert!(listed.contains(&"files/content.md"));
    assert!(listed.contains(&inline_path.as_str()));
    let digest_entry = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == inline_path.as_str())
        .unwrap();
    assert_eq!(digest_entry["sha256"], sha256_hex(&new_image).as_str());

    // 重放清空批次与更早批次：仍只有一份冲突稿、不复活、B 仍在回收站。
    let conn = rusqlite::Connection::open(
        offline.info().root.join(".fullfold/sync/state.db"),
    )
    .unwrap();
    conn.execute(
        "UPDATE cursors SET seq = 0 WHERE device_id = ?1",
        [&purge_device_id],
    )
    .unwrap();
    drop(conn);
    let _ = offline.sync_pull(&remote).unwrap();
    assert!(offline.item(&article_id).is_err());
    assert!(offline.trash_snapshot().unwrap().contains_key(&other_id));
    assert!(!offline.trash_snapshot().unwrap().contains_key(&article_id));
    assert_eq!(conflict_manifests(offline).len(), 1);
}

#[test]
fn purge_exact_id_set_separates_other_trash_and_preserves_conflict_in_both_directions() {
    run_exact_purge_both_directions(0);
    run_exact_purge_both_directions(1);
}

#[test]
fn purge_conflict_preservation_failure_keeps_edit_and_retry_is_idempotent() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let (a, b) = (&devices[0], &devices[1]);
    let id = a
        .save_capture(&article_payload("# 保护失败测试\n\n原始正文。", 30, "保护失败"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();

    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    a.sync_push(&remote).unwrap();
    let a_device = a.sync_status().unwrap().device_id.unwrap();
    let purge_batch = latest_batch(&remote, &a_device);
    let purge_change = purge_batch
        .changes
        .iter()
        .find(|change| matches!(change.body, ChangeBody::Purge { .. }))
        .unwrap();
    let purge_change_id = purge_change.change_id.clone();

    // 乙离线修改 A 后，保存冲突稿的目录被障碍文件占住。
    b.patch(
        &id,
        &Patch {
            title: Some("乙离线标题".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let unlocked = item_dir_of(b, &id);
    let inline_path = files_tree(b, &id)
        .keys()
        .find(|path| path.starts_with("files/inline/"))
        .cloned()
        .unwrap();
    let edited_body = "# 乙离线正文\n\n必须保留。\n".as_bytes().to_vec();
    let edited_image = png_bytes(177);
    fs::write(unlocked.join("files/content.md"), &edited_body).unwrap();
    fs::write(unlocked.join(&inline_path), &edited_image).unwrap();
    mark_dirty(b, &id);
    let blocker = b.info().root.join(".fullfold/sync/purge-conflicts");
    fs::write(&blocker, b"blocked").unwrap();

    let cancel = AtomicBool::new(false);
    let failed = b.cloud_sync_run_with_storage(
        &remote,
        CloudSyncAction::SyncNow,
        &cancel,
        &mut |_| {},
    );
    assert!(failed.is_err(), "冲突稿保存失败时必须报错重试");
    let located = item_dir_of(b, &id);
    assert_eq!(fs::read(located.join("files/content.md")).unwrap(), edited_body);
    assert_eq!(fs::read(located.join(&inline_path)).unwrap(), edited_image);
    assert_eq!(fs::read_to_string(located.join("item.json")).unwrap().contains("乙离线标题"), true);
    assert!(b.info().root.join(".fullfold/sync/purge-conflicts").is_file());
    assert!(
        b.sync_status().unwrap().cursors.get(&a_device).copied().unwrap_or(0)
            < purge_batch.seq,
        "保存冲突稿失败不得推进过清空批次"
    );

    fs::remove_file(&blocker).unwrap();
    run_production_sync(b, &remote);
    assert!(b.item(&id).is_err());
    assert!(!b.trash_snapshot().unwrap().contains_key(&id));
    let manifests = conflict_manifests(b);
    assert_eq!(manifests.len(), 1);
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifests[0]).unwrap()).unwrap();
    assert_eq!(manifest["operation_id"], purge_change_id.as_str());
    assert_eq!(manifest["item_id"], id.as_str());
    let draft_dir = manifests[0].parent().unwrap();
    assert_eq!(fs::read(draft_dir.join("files/content.md")).unwrap(), edited_body);
    assert_eq!(fs::read(draft_dir.join(&inline_path)).unwrap(), edited_image);

    // 已有游标再拉一次不重复生成冲突稿。
    run_production_sync(b, &remote);
    assert_eq!(conflict_manifests(b).len(), 1);
    let dirs = fs::read_dir(b.info().root.join(".fullfold/sync/purge-conflicts"))
        .unwrap()
        .filter_map(|entry| entry.ok())
        .count();
    assert_eq!(dirs, 1);
}

#[test]
fn sender_purge_queue_failure_keeps_trash_and_retry_queues_exact_set_once() {
    let root = tempfile::tempdir().unwrap();
    let lib = Fullfold::open_with_sync_install_id(
        root.path().join("lib"),
        "install-purge-sender",
    )
    .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    lib.sync_enable_with_protocol(SYNC_PROTOCOL_V2).unwrap();
    let id = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(5),
                filename: "purge-me.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone();
    lib.sync_push(&remote).unwrap();
    lib.trash(std::slice::from_ref(&id)).unwrap();
    lib.sync_push(&remote).unwrap();

    let state = lib.info().root.join(".fullfold/sync/state.db");
    let conn = rusqlite::Connection::open(&state).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER reject_purge_pending BEFORE INSERT ON pending
         WHEN NEW.item_id = '__purge__'
         BEGIN SELECT RAISE(FAIL, 'injected purge queue failure'); END;",
    )
    .unwrap();
    drop(conn);
    let err = lib.empty_trash().unwrap_err().to_string();
    assert!(err.contains("清空") || err.contains("injected"), "{err}");
    assert!(lib.trash_snapshot().unwrap().contains_key(&id));
    let conn = rusqlite::Connection::open(&state).unwrap();
    conn.execute_batch("DROP TRIGGER reject_purge_pending").unwrap();
    drop(conn);

    assert_eq!(lib.empty_trash().unwrap(), vec![id.clone()]);
    lib.sync_push(&remote).unwrap();
    let device = lib.sync_status().unwrap().device_id.unwrap();
    let batch = latest_batch(&remote, &device);
    let purges: Vec<_> = batch
        .changes
        .iter()
        .filter_map(|change| match &change.body {
            ChangeBody::Purge {
                operation_id,
                item_ids,
            } => Some((operation_id.clone(), item_ids.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(purges.len(), 1);
    assert_eq!(purges[0].1, vec![id.clone()]);
    assert_eq!(purges[0].0, batch.changes.iter().find(|c| matches!(c.body, ChangeBody::Purge { .. })).unwrap().change_id);
    assert_eq!(lib.sync_push(&remote).unwrap().seq, None);
}

fn reopen_v2_device(root: &Path, idx: usize) -> Fullfold {
    Fullfold::open_with_sync_install_id(
        root.join(format!("lib_{idx}")),
        format!("install-purge-{idx}"),
    )
    .unwrap()
}

fn trash_id_set(lib: &Fullfold) -> std::collections::BTreeSet<String> {
    lib.trash_snapshot().unwrap().keys().cloned().collect()
}

fn active_total(lib: &Fullfold) -> usize {
    lib.query(&Filter::default(), Sort::AddedDesc, 0, 1000)
        .unwrap()
        .total
}

fn remote_purges(remote: &LocalDirStorage, device_id: &str) -> Vec<(String, Vec<String>)> {
    let mut keys = remote.list(&format!("batches/{device_id}/")).unwrap();
    keys.sort();
    let mut out = Vec::new();
    for key in keys {
        let batch: RemoteBatch =
            serde_json::from_slice(&remote.get(&key).unwrap().unwrap()).unwrap();
        for change in batch.changes {
            if let ChangeBody::Purge {
                operation_id,
                item_ids,
            } = change.body
            {
                out.push((operation_id, item_ids));
            }
        }
    }
    out
}

fn write_pending_purge(conn: &rusqlite::Connection, ids: &[String]) {
    let device_id: String = conn
        .query_row("SELECT value FROM meta WHERE key='device_id'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let version: u64 = conn
        .query_row(
            "SELECT value FROM meta WHERE key='next_device_version'",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
        .parse()
        .unwrap();
    let stamp = format!("{device_id}-{version}");
    let mut sorted = ids.to_vec();
    sorted.sort();
    let body = serde_json::json!({
        "stamp": stamp,
        "device_version": version,
        "body": {"op": "purge", "operation_id": stamp, "item_ids": sorted}
    });
    conn.execute(
        "INSERT OR REPLACE INTO pending(item_id, body) VALUES('__purge__', ?1)",
        [serde_json::to_string(&body).unwrap()],
    )
    .unwrap();
    conn.execute(
        "UPDATE meta SET value=?1 WHERE key='next_device_version'",
        [(version + 1).to_string()],
    )
    .unwrap();
}

/// 构造与进程在 empty_trash 中段被杀一致的持久状态，再按生产重启流程打开并同步。
fn setup_crash_fixture(
    total: usize,
    deleted_count: usize,
    omit_added_at: bool,
) -> (
    tempfile::TempDir,
    Vec<String>,
    Vec<String>,
    LocalDirStorage,
    String,
) {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let (d0, d1) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let mut ids = Vec::new();
    let mut added_at = BTreeMap::new();
    for i in 0..total {
        let id = d0
            .save_capture(&article_payload(&format!("# 崩溃条目 {i}\n\n正文。"), (i as u8).wrapping_add(20), &format!("崩溃条目 {i}")), &mut |_| {})
            .unwrap()
            .items[0]
            .clone();
        added_at.insert(id.clone(), d0.item(&id).unwrap().added_at);
        ids.push(id);
    }
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    let device = d0.sync_status().unwrap().device_id.unwrap();
    d0.trash(&ids).unwrap();
    drop(devices);

    let lib0 = root.path().join("lib_0");
    let conn = rusqlite::Connection::open(lib0.join(".fullfold/sync/state.db")).unwrap();
    for id in ids.iter().take(deleted_count) {
        fs::remove_dir_all(lib0.join(".fullfold/trash").join(id)).unwrap();
        conn.execute("DELETE FROM pending WHERE item_id=?1", [id])
            .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
            rusqlite::params![format!("local_purge:{id}"), "1"],
        )
        .unwrap();
        if !omit_added_at {
            conn.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
                rusqlite::params![
                    format!("local_purge_added_at:{id}"),
                    added_at[id].to_string()
                ],
            )
            .unwrap();
        }
    }
    write_pending_purge(&conn, &ids);
    drop(conn);
    // 清空循环在入口即标记索引 dirty；进程崩溃后重开据此重扫磁盘真相源。
    let index = rusqlite::Connection::open(lib0.join(".fullfold/index.db")).unwrap();
    index
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('dirty', '1')",
            [],
        )
        .unwrap();
    drop(index);
    let cleared: Vec<String> = ids.iter().take(deleted_count).cloned().collect();
    (root, ids, cleared, remote, device)
}

fn assert_after_crash_restart(total: usize, deleted_count: usize, omit_added_at: bool) {
    let (root, ids, cleared, remote, device) =
        setup_crash_fixture(total, deleted_count, omit_added_at);
    let attachments_before = remote.list("attachments/").unwrap().len();
    let d0 = reopen_v2_device(root.path(), 0);
    let d1 = reopen_v2_device(root.path(), 1);
    let remaining: std::collections::BTreeSet<String> =
        ids.iter().skip(deleted_count).cloned().collect();
    run_production_sync(&d0, &remote);
    run_production_sync(&d1, &remote);

    assert_eq!(trash_id_set(&d0), remaining, "source keeps only undeleted trash");
    assert_eq!(trash_id_set(&d1), remaining, "peer matches source exactly");
    assert_eq!(active_total(&d0), 0);
    assert_eq!(active_total(&d1), 0);
    assert_eq!(d0.sync_status().unwrap().pending_changes, 0);
    assert_eq!(d1.sync_status().unwrap().pending_changes, 0);

    let purges = remote_purges(&remote, &device);
    let mut expected_cleared = cleared;
    expected_cleared.sort();
    if deleted_count == 0 {
        assert!(purges.is_empty(), "未删任何条目时不得发送清空批次");
    } else {
        assert_eq!(purges.len(), 1, "一次清空应只发布一个精确集合");
        assert_eq!(purges[0].1, expected_cleared, "只发送实际已清空的 IDs");
    }
    assert!(
        purges.iter().all(|(_, ids)| !ids.iter().any(|id| remaining.contains(id))),
        "未删条目绝不能出现在清空集合"
    );
    assert_eq!(remote.list("attachments/").unwrap().len(), attachments_before);
    let purges_after_first = remote_purges(&remote, &device);
    run_production_sync(&d0, &remote);
    run_production_sync(&d1, &remote);
    assert_eq!(
        remote_purges(&remote, &device),
        purges_after_first,
        "已发布清空后重试同步不得重复发送"
    );

    // 剩余条目仍可在源端重试清空，并精确同步到对端，不复活、不产生冲突稿。
    if deleted_count < total {
        let deleted_now = d0.empty_trash().unwrap();
        let mut expected_retry: Vec<String> = remaining.iter().cloned().collect();
        expected_retry.sort();
        let mut deleted_now_sorted = deleted_now.clone();
        deleted_now_sorted.sort();
        assert_eq!(deleted_now_sorted, expected_retry);
        run_production_sync(&d0, &remote);
        run_production_sync(&d1, &remote);
        assert!(trash_id_set(&d0).is_empty());
        assert!(trash_id_set(&d1).is_empty());
        assert_eq!(active_total(&d0), 0);
        assert_eq!(active_total(&d1), 0);
        assert_eq!(d0.sync_status().unwrap().pending_changes, 0);
        assert_eq!(d1.sync_status().unwrap().pending_changes, 0);
    }
    assert!(!d0.info().root.join(".fullfold/sync/purge-conflicts").exists());
    assert!(!d1.info().root.join(".fullfold/sync/purge-conflicts").exists());
}

#[test]
fn crash_recovery_reconciles_purge_queue_at_before_mid_and_after_boundaries() {
    // 删前（已入队未开始删）、删中（删了一部分）、删完尚未发布三个崩溃边界。
    assert_after_crash_restart(8, 0, true);
    assert_after_crash_restart(10, 4, true);
    assert_after_crash_restart(6, 6, false);
}

#[test]
fn crash_with_file_index_mismatch_protects_undeleted_item_from_purge() {
    let (root, ids, cleared, remote, device) = setup_crash_fixture(4, 1, false);
    // 再模拟一个只删掉一半（item.json 已丢但目录仍在）的条目：索引重扫后两者不一致。
    let ambiguous = ids[1].clone();
    let partial_dir = root.path().join("lib_0/.fullfold/trash").join(&ambiguous);
    fs::remove_file(partial_dir.join("item.json")).unwrap();
    let conn = rusqlite::Connection::open(
        root.path().join("lib_0/.fullfold/sync/state.db"),
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, '1')",
        rusqlite::params![format!("local_purge:{ambiguous}")],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
        rusqlite::params![
            format!("local_purge_added_at:{ambiguous}"),
            "0".to_string()
        ],
    )
    .unwrap();
    drop(conn);
    let d0 = reopen_v2_device(root.path(), 0);
    let d1 = reopen_v2_device(root.path(), 1);
    run_production_sync(&d0, &remote);
    run_production_sync(&d1, &remote);

    let purges = remote_purges(&remote, &device);
    assert_eq!(purges.len(), 1);
    assert_eq!(purges[0].1, cleared);
    assert!(
        !purges[0].1.contains(&ambiguous),
        "文件仍在但索引缺失的条目不得进入清空集合"
    );
    assert!(
        partial_dir.is_dir(),
        "不一致条目应保留本地残留目录而非删除"
    );
    assert!(
        d1.trash_snapshot().unwrap().contains_key(&ambiguous),
        "对端该条目应保留在回收站，不被清空"
    );
}

#[test]
fn partial_local_purge_failure_keeps_uncleared_item_out_of_purge_and_retry_finishes_it() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let (d0, d1) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let mut ids = Vec::new();
    for i in 0..4 {
        ids.push(
            d0.save_capture(
                &article_payload(&format!("# 部分失败 {i}\n\n正文。"), (i as u8) + 40, "部分失败"),
                &mut |_| {},
            )
            .unwrap()
            .items[0]
            .clone(),
        );
    }
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    let device = d0.sync_status().unwrap().device_id.unwrap();
    let canonical_paths: BTreeMap<String, PathBuf> = ids
        .iter()
        .map(|id| (id.clone(), item_dir_of(d0, id)))
        .collect();
    d0.trash(&ids).unwrap();
    let blocked = ids[1].clone();
    // 在已移入回收站的条目规范路径放障碍文件：不破坏回收站里的未删条目。
    let obstacle = canonical_paths[&blocked].clone();
    fs::create_dir_all(obstacle.parent().unwrap()).unwrap();
    fs::write(&obstacle, b"blocked").unwrap();

    let failed = d0.empty_trash().unwrap_err().to_string();
    assert!(
        failed.contains("普通目录") || failed.contains("清空"),
        "{failed}"
    );
    assert!(d0.trash_snapshot().unwrap().contains_key(&blocked));
    let purges_before = remote_purges(&remote, &device);
    assert!(purges_before.is_empty());

    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    let purges = remote_purges(&remote, &device);
    assert_eq!(purges.len(), 1, "只发布实际删掉的 3 项");
    let mut expected_deleted: Vec<String> =
        ids.iter().filter(|id| **id != blocked).cloned().collect();
    expected_deleted.sort();
    assert_eq!(purges[0].1, expected_deleted);
    assert_eq!(trash_id_set(d0), std::collections::BTreeSet::from([blocked.clone()]));
    assert_eq!(trash_id_set(d1), trash_id_set(d0));

    fs::remove_file(&obstacle).unwrap();
    let deleted = d0.empty_trash().unwrap();
    assert_eq!(deleted, vec![blocked.clone()]);
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    assert!(trash_id_set(d0).is_empty());
    assert!(trash_id_set(d1).is_empty());
    assert_eq!(d0.sync_status().unwrap().pending_changes, 0);
    assert_eq!(d1.sync_status().unwrap().pending_changes, 0);
    let purges_after = remote_purges(&remote, &device);
    assert_eq!(purges_after.len(), 2);
    assert_eq!(purges_after[1].1, vec![blocked]);
}

fn setup_quarantine_crash_fixture(
    total: usize,
    quarantined: usize,
    partial_residue: bool,
) -> (tempfile::TempDir, Vec<String>, Vec<String>, LocalDirStorage, String) {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let (d0, d1) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let mut ids = Vec::new();
    let mut added_at = BTreeMap::new();
    for i in 0..total {
        let id = d0
            .save_capture(
                &article_payload(
                    &format!("# 隔离崩溃 {i}\n\n正文。"),
                    (i as u8).wrapping_add(70),
                    "隔离崩溃",
                ),
                &mut |_| {},
            )
            .unwrap()
            .items[0]
            .clone();
        added_at.insert(id.clone(), d0.item(&id).unwrap().added_at);
        ids.push(id);
    }
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    let device = d0.sync_status().unwrap().device_id.unwrap();
    d0.trash(&ids).unwrap();
    drop(devices);

    let lib0 = root.path().join("lib_0");
    let residue_root = lib0.join(".fullfold/purge-residue");
    let conn = rusqlite::Connection::open(lib0.join(".fullfold/sync/state.db")).unwrap();
    for id in ids.iter().take(quarantined) {
        fs::create_dir_all(&residue_root).unwrap();
        fs::rename(
            lib0.join(".fullfold/trash").join(id),
            residue_root.join(id),
        )
        .unwrap();
        if partial_residue {
            // 模拟隔离残料物理清理中断：只剩 files/，item.json 已删。
            fs::remove_file(residue_root.join(id).join("item.json")).unwrap();
        }
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, '1')",
            rusqlite::params![format!("local_purge:{id}")],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
            rusqlite::params![
                format!("local_purge_added_at:{id}"),
                added_at[id].to_string()
            ],
        )
        .unwrap();
    }
    write_pending_purge(&conn, &ids);
    drop(conn);
    let index = rusqlite::Connection::open(lib0.join(".fullfold/index.db")).unwrap();
    index
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('dirty', '1')",
            [],
        )
        .unwrap();
    drop(index);
    // 旧版本遗留的残缺目录：不在待发队列、不在索引里，必须原样保留且不被清理。
    let orphan = lib0.join(".fullfold/trash/old-orphan/files");
    fs::create_dir_all(&orphan).unwrap();
    fs::write(orphan.join("content.md"), b"old orphan").unwrap();
    let cleared: Vec<String> = ids.iter().take(quarantined).cloned().collect();
    (root, ids, cleared, remote, device)
}

#[test]
fn crash_after_atomic_rename_and_cleanup_interruption_are_recognized_and_retried() {
    for partial_residue in [false, true] {
        let (root, ids, cleared, remote, device) =
            setup_quarantine_crash_fixture(8, 3, partial_residue);
        let hidden_ids = ids[3..].to_vec();
        let d0 = reopen_v2_device(root.path(), 0);
        let d1 = reopen_v2_device(root.path(), 1);
        let remaining: std::collections::BTreeSet<String> = hidden_ids.iter().cloned().collect();
        let attachments_before = remote.list("attachments/").unwrap().len();

        assert_eq!(trash_id_set(&d0), remaining, "重启时原子改名条目已离开回收站");
        assert!(d0.info().root.join(".fullfold/purge-residue").read_dir().unwrap().next().is_none(),
            "启动对账后应清理掉已确认成功的隔离残料");
        let old_orphan = d0.info().root.join(".fullfold/trash/old-orphan/files/content.md");
        assert!(old_orphan.is_file(), "旧残缺目录不得被猜测清理");

        run_production_sync(&d0, &remote);
        run_production_sync(&d1, &remote);
        assert_eq!(trash_id_set(&d0), remaining);
        assert_eq!(trash_id_set(&d1), remaining);
        assert_eq!(d0.sync_status().unwrap().pending_changes, 0);
        assert_eq!(d1.sync_status().unwrap().pending_changes, 0);
        let purges = remote_purges(&remote, &device);
        let mut expected = cleared.clone();
        expected.sort();
        assert_eq!(purges.len(), 1);
        assert_eq!(purges[0].1, expected, "只发送真正原子提交清空的稳定 ID");
        assert!(old_orphan.is_file(), "同步/重启都不得触碰旧残缺目录");
        assert_eq!(remote.list("attachments/").unwrap().len(), attachments_before);
    }
}

#[test]
fn rename_failure_keeps_complete_trash_item_and_retry_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let (d0, d1) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let mut ids = Vec::new();
    for i in 0..3 {
        ids.push(
            d0.save_capture(
                &article_payload(&format!("# 占用失败 {i}\n\n正文。"), (i as u8) + 90, "占用失败"),
                &mut |_| {},
            )
            .unwrap()
            .items[0]
            .clone(),
        );
    }
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    let device = d0.sync_status().unwrap().device_id.unwrap();
    d0.trash(&ids).unwrap();
    let blocker = d0.info().root.join(".fullfold/purge-residue");
    fs::write(&blocker, b"locked").unwrap();

    let err = d0.empty_trash().unwrap_err().to_string();
    assert!(err.contains("清空") || err.contains("普通目录"), "{err}");
    assert_eq!(trash_id_set(d0), ids.iter().cloned().collect());
    for id in &ids {
        assert!(
            d0.info().root.join(".fullfold/trash").join(id).join("item.json").is_file(),
            "改名失败必须保留完整回收站条目：{id}"
        );
        assert!(d0.item(id).unwrap().title.starts_with("占用失败"));
    }
    assert!(remote_purges(&remote, &device).is_empty(), "失败不得发清空批次");

    fs::remove_file(&blocker).unwrap();
    let mut deleted = d0.empty_trash().unwrap();
    deleted.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(deleted, expected);
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    assert!(trash_id_set(d0).is_empty());
    assert!(trash_id_set(d1).is_empty());
    assert_eq!(active_total(d0), 0);
    assert_eq!(active_total(d1), 0);
    let purges = remote_purges(&remote, &device);
    assert_eq!(purges.len(), 1);
    assert_eq!(purges[0].1, expected);
}

#[test]
fn receiver_purge_rename_failure_keeps_visible_item_and_single_draft_then_retries() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let (d0, d1) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let mut ids = Vec::new();
    for i in 0..3 {
        ids.push(
            d0.save_capture(
                &article_payload(&format!("# 接收失败 {i}\n\n正文。"), (i as u8) + 110, "接收失败"),
                &mut |_| {},
            )
            .unwrap()
            .items[0]
            .clone(),
        );
    }
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    ids.sort();
    let edited = ids[0].clone();
    d1.patch(
        &edited,
        &Patch {
            title: Some("接收端离线标题".trim().to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    d0.trash(&ids).unwrap();
    d0.empty_trash().unwrap();
    run_production_sync(d0, &remote);

    let blocker = d1.info().root.join(".fullfold/purge-residue");
    fs::write(&blocker, b"locked").unwrap();
    let cancel = AtomicBool::new(false);
    let failed = d1.cloud_sync_run_with_storage(
        &remote,
        CloudSyncAction::SyncNow,
        &cancel,
        &mut |_| {},
    );
    assert!(failed.is_err(), "接收端改名失败应报错保留原条目");
    assert!(d1.item(&edited).is_ok(), "接收端条目必须仍完整可见");
    assert_eq!(d1.item(&edited).unwrap().title, "接收端离线标题");
    assert_eq!(d1.sync_status().unwrap().pending_changes, 1);
    assert_eq!(conflict_manifests(d1).len(), 1, "改名失败前已单独保留冲突稿");
    assert!(trash_id_set(d1).is_empty());

    fs::remove_file(&blocker).unwrap();
    run_production_sync(d1, &remote);
    assert!(d1.item(&edited).is_err());
    assert!(trash_id_set(d1).is_empty());
    assert_eq!(d1.sync_status().unwrap().pending_changes, 0);
    assert_eq!(conflict_manifests(d1).len(), 1, "重试不得重复生成冲突稿");
    run_production_sync(d1, &remote);
    assert_eq!(conflict_manifests(d1).len(), 1);
    assert_eq!(conflict_manifests(d0).len(), 0);
}

#[test]
fn receiver_crash_after_atomic_rename_cleans_orphan_and_advances_without_resurrection() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_v2_devices(root.path(), 2);
    let (d0, d1) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let mut ids = Vec::new();
    for i in 0..3 {
        ids.push(
            d0.save_capture(
                &article_payload(&format!("# 接收崩溃 {i}\n\n正文。"), (i as u8) + 130, "接收崩溃"),
                &mut |_| {},
            )
            .unwrap()
            .items[0]
            .clone(),
        );
    }
    run_production_sync(d0, &remote);
    run_production_sync(d1, &remote);
    let mut sorted = ids.clone();
    sorted.sort();
    let victim = sorted[0].clone();
    let victim_dir = item_dir_of(d1, &victim);
    d0.trash(&ids).unwrap();
    d0.empty_trash().unwrap();
    run_production_sync(d0, &remote);
    drop(devices);

    let lib1 = root.path().join("lib_1");
    let residue = lib1.join(".fullfold/purge-residue");
    fs::create_dir_all(&residue).unwrap();
    fs::rename(&victim_dir, residue.join(&victim)).unwrap();
    let index = rusqlite::Connection::open(lib1.join(".fullfold/index.db")).unwrap();
    index
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('dirty', '1')",
            [],
        )
        .unwrap();
    drop(index);
    let d1 = reopen_v2_device(root.path(), 1);
    assert!(d1.item(&victim).is_err(), "原子改名条目重启后不可见");
    assert!(
        !residue.join(&victim).exists(),
        "重启清理本次隔离残料后不留下孤儿"
    );
    run_production_sync(&d1, &remote);
    assert_eq!(active_total(&d1), 0);
    assert!(trash_id_set(&d1).is_empty());
    assert_eq!(d1.sync_status().unwrap().pending_changes, 0);
    assert!(!d1.info().root.join(".fullfold/trash").join(&victim).exists());
}
