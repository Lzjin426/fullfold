//! T2 返修回归：本机安装标识绑定、同路径换机/进行中批次复制、视频与实况原件按需边界。

use std::cell::Cell;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use fullfold_core::sync::{BoundedObject, ConditionalPut, LocalDirStorage, SyncStorage};
use fullfold_core::video::VideoClippingRequest;
use fullfold_core::{Backend, CoreError, Fullfold, ImportSource, ItemKind, Patch};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(12, 12);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 3),
            seed.wrapping_add(y as u8 * 5),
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
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64_encode(bytes))
}

fn copy_dir_all(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_all(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn item_json_dir(library: &Fullfold, id: &str) -> PathBuf {
    let file = library.original_path(&id.to_string()).unwrap();
    let mut dir = file.parent().unwrap().to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir.parent().expect("应能找到 item.json").to_path_buf();
    }
    dir
}

fn import_png(library: &Fullfold, name: &str, bytes: Vec<u8>) -> String {
    library
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: name.to_string(),
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone()
}

struct FailingBatchStorage<'a> {
    inner: &'a LocalDirStorage,
    failed: Cell<bool>,
}

impl SyncStorage for FailingBatchStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        if key.starts_with("batches/") && !self.failed.replace(true) {
            return Err(CoreError::Io(std::io::Error::other(
                "injected batch publish failure",
            )));
        }
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

fn state_meta(lib_dir: &Path, key: &str) -> Option<String> {
    let db = rusqlite::Connection::open(lib_dir.join(".fullfold/sync/state.db")).unwrap();
    db.query_row("SELECT value FROM meta WHERE key=?1", [key], |row| {
        row.get(0)
    })
    .ok()
}

#[test]
fn install_binding_rebinds_same_path_new_machine_and_stays_stable_on_restart() {
    let root = tempfile::tempdir().unwrap();
    let lib_dir = root.path().join("lib_same_path");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib_dir, "install-machine-a").unwrap();
    let status_a = library.sync_enable().unwrap();
    let device_a = status_a.device_id.clone().unwrap();
    let _first = import_png(&library, "one.png", png_bytes(1));
    assert_eq!(library.sync_push(&remote).unwrap().seq, Some(1));
    let _second = import_png(&library, "two.png", png_bytes(2));
    let status_before_copy = library.sync_status().unwrap();
    assert_eq!(status_before_copy.next_batch_seq, 2);
    assert_eq!(status_before_copy.pending_changes, 1);
    assert_eq!(
        status_before_copy.device_id.as_deref(),
        Some(device_a.as_str())
    );
    drop(library);

    // 备份完整图库（含同步状态），再模拟另一台机器占用同一绝对路径。
    let backup = root.path().join("backup");
    copy_dir_all(&lib_dir, &backup);
    fs::remove_dir_all(&lib_dir).unwrap();
    copy_dir_all(&backup, &lib_dir);

    let library_b = Fullfold::open_with_sync_install_id(&lib_dir, "install-machine-b").unwrap();
    let status_b = library_b.sync_status().unwrap();
    let device_b = status_b.device_id.clone().unwrap();
    assert_ne!(
        device_b, device_a,
        "同路径换安装标识必须换新设备，不能冒用旧设备"
    );
    assert_eq!(
        status_b.next_batch_seq, 1,
        "换机后批次号从头开始，不冒用旧批次号"
    );
    assert_eq!(status_b.pending_changes, 1);
    assert_ne!(
        state_meta(&lib_dir, "device_binding").unwrap(),
        state_meta(&backup, "device_binding").unwrap()
    );
    let pushed = library_b.sync_push(&remote).unwrap();
    assert_eq!(pushed.seq, Some(1));
    assert_eq!(pushed.changes, 1);
    let keys = remote.list("batches/").unwrap();
    assert!(keys.contains(&format!("batches/{device_a}/1.json")));
    assert!(keys.contains(&format!("batches/{device_b}/1.json")));
    assert!(!keys.contains(&format!("batches/{device_a}/2.json")));
    let original_progress: serde_json::Value = serde_json::from_slice(
        &remote
            .get(&format!("devices/{device_a}/progress.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(original_progress["latest_seq"], 1);
    let batch_b: serde_json::Value = serde_json::from_slice(
        &remote
            .get(&format!("batches/{device_b}/1.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(batch_b["device_id"], device_b);
    assert!(
        batch_b["changes"][0]["change_id"]
            .as_str()
            .unwrap()
            .starts_with(&device_b)
    );

    // 同机重启：安装标识与图库绑定均匹配，设备 ID 稳定且继续使用下一批次号。
    drop(library_b);
    let library_b = Fullfold::open_with_sync_install_id(&lib_dir, "install-machine-b").unwrap();
    let status_restart = library_b.sync_status().unwrap();
    assert_eq!(status_restart.device_id.as_deref(), Some(device_b.as_str()));
    assert_eq!(status_restart.next_batch_seq, 2);
    let _third = import_png(&library_b, "three.png", png_bytes(3));
    let pushed_restart = library_b.sync_push(&remote).unwrap();
    assert_eq!(pushed_restart.seq, Some(2));
    assert!(
        remote
            .list("batches/")
            .unwrap()
            .contains(&format!("batches/{device_b}/2.json"))
    );
}

#[test]
fn missing_or_unknown_install_identity_safely_rejects_sync_operations() {
    let root = tempfile::tempdir().unwrap();
    let lib_dir = root.path().join("lib_identity");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib_dir, "install-known").unwrap();
    library.sync_enable().unwrap();
    let id = import_png(&library, "sample.png", png_bytes(4));
    drop(library);

    // 空/非法显式安装标识：同步操作拒绝，本地条目仍可读。
    for invalid in ["", "bad id with space"] {
        let opened = Fullfold::open_with_sync_install_id(&lib_dir, invalid).unwrap();
        assert!(opened.sync_status().is_err());
        assert!(opened.sync_push(&remote).is_err());
        assert_eq!(opened.item(&id).unwrap().title, "sample");
    }

    // 状态库缺少安装绑定元信息：不得静默沿用旧 device_id。
    let db = rusqlite::Connection::open(lib_dir.join(".fullfold/sync/state.db")).unwrap();
    db.execute("DELETE FROM meta WHERE key='install_binding'", [])
        .unwrap();
    drop(db);
    let opened = Fullfold::open_with_sync_install_id(&lib_dir, "install-known").unwrap();
    let err = opened.sync_status().unwrap_err().to_string();
    assert!(err.contains("绑定") || err.contains("身份"), "{err}");
    assert!(opened.sync_push(&remote).is_err());
    assert_eq!(opened.item(&id).unwrap().title, "sample");
}

#[test]
fn copied_inflight_library_keeps_newer_edits_and_does_not_reuse_old_batch_seq() {
    let root = tempfile::tempdir().unwrap();
    let lib_src = root.path().join("lib_src");
    let lib_copy = root.path().join("lib_copy");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let source = Fullfold::open_with_sync_install_id(&lib_src, "install-inflight").unwrap();
    let status = source.sync_enable().unwrap();
    let device_src = status.device_id.unwrap();
    let id1 = import_png(&source, "first.png", png_bytes(10));
    assert_eq!(source.sync_push(&remote).unwrap().seq, Some(1));
    let id2 = import_png(&source, "second.png", png_bytes(11));
    let id3 = import_png(&source, "third.png", png_bytes(12));
    let old_third_title = source.item(&id3).unwrap().title.clone();
    source
        .patch(
            &id1,
            &Patch {
                title: Some("旧批次第一稿".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let failing = FailingBatchStorage {
        inner: &remote,
        failed: Cell::new(false),
    };
    assert!(source.sync_push(&failing).is_err());
    let inflight_status = source.sync_status().unwrap();
    assert_eq!(inflight_status.inflight_seq, Some(2));
    assert_eq!(inflight_status.pending_changes, 0);

    // 进行中批次还未落盘时，同一条目又编辑出新稿；第三条保持旧快照无新待发。
    source
        .patch(
            &id1,
            &Patch {
                title: Some("新待发第一稿".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    source
        .patch(
            &id2,
            &Patch {
                title: Some("新待发第二稿".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let after_edit = source.sync_status().unwrap();
    assert_eq!(after_edit.inflight_seq, Some(2));
    assert_eq!(after_edit.pending_changes, 2);
    drop(source);

    copy_dir_all(&lib_src, &lib_copy);
    let copy = Fullfold::open_with_sync_install_id(&lib_copy, "install-inflight").unwrap();
    let copy_status = copy.sync_status().unwrap();
    let device_copy = copy_status.device_id.clone().unwrap();
    assert_ne!(device_copy, device_src);
    assert_eq!(copy_status.next_batch_seq, 1);
    assert_eq!(copy_status.inflight_seq, None);
    assert_eq!(copy_status.pending_changes, 3);

    let pushed = copy.sync_push(&remote).unwrap();
    assert_eq!(pushed.seq, Some(1));
    assert_eq!(pushed.changes, 3);
    let batch_path = format!("batches/{device_copy}/1.json");
    let batch: serde_json::Value =
        serde_json::from_slice(&remote.get(&batch_path).unwrap().unwrap()).unwrap();
    assert_eq!(batch["device_id"], device_copy);
    let changes = batch["changes"].as_array().unwrap();
    let change_for = |id: &str| {
        changes
            .iter()
            .find(|change| change["item_id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("批次缺少条目 {id}: {batch}"))
    };
    let c1 = change_for(&id1);
    assert_eq!(c1["op"], "update");
    assert_eq!(c1["fields"]["title"]["value"]["text"], "新待发第一稿");
    let c2 = change_for(&id2);
    assert_eq!(c2["op"], "create");
    assert_eq!(c2["item"]["title"], "新待发第二稿");
    let c3 = change_for(&id3);
    assert_eq!(c3["op"], "create");
    assert_eq!(c3["item"]["title"], old_third_title.as_str());
    assert!(
        !changes.iter().any(|change| {
            change["item_id"] == id1 && change["fields"]["title"]["value"]["text"] == "旧批次第一稿"
        }),
        "旧批次快照绝不能覆盖同一新稿"
    );
    let keys = remote.list("batches/").unwrap();
    assert!(!keys.contains(&format!("batches/{device_src}/2.json")));
    assert!(!keys.contains(&format!("batches/{device_copy}/2.json")));
}

#[test]
fn video_and_live_photo_originals_stay_on_demand_while_identity_and_local_files_survive() {
    let root = tempfile::tempdir().unwrap();
    let lib_a = root.path().join("lib_a");
    let lib_b = root.path().join("lib_b");
    let a = Fullfold::open_with_sync_install_id(&lib_a, "install-video-a").unwrap();
    fs::create_dir_all(lib_b.join(".fullfold")).unwrap();
    fs::copy(
        lib_a.join(".fullfold").join("library.json"),
        lib_b.join(".fullfold").join("library.json"),
    )
    .unwrap();
    let b = Fullfold::open_with_sync_install_id(&lib_b, "install-video-b").unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));

    // 真实本地导入视频：合成视频文件 +  Poster。
    let fake_video = vec![0x5A; 24_000];
    let local_video_path = root.path().join("fixture-local.mp4");
    fs::write(&local_video_path, &fake_video).unwrap();
    let poster_path = root.path().join("fixture-poster.png");
    fs::write(&poster_path, png_bytes(20)).unwrap();
    let local_id = a
        .import(
            vec![ImportSource::LocalVideo {
                path: local_video_path,
                filename: "local.mp4".to_string(),
                poster: Some(poster_path),
                duration_ms: 1234,
                width: 320,
                height: 240,
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone();
    let local_a = a.item(&local_id).unwrap();
    assert_eq!(local_a.kind, ItemKind::Video);
    assert!(local_a.video_file.is_some());
    assert!(local_a.videos[0].file.is_some());
    assert!(local_a.videos[0].bytes > 0);
    assert!(a.video_state(&local_id).unwrap().ready);

    // 真实实况照片导入：图片 + 伴生 mov。
    let live_bytes = vec![0x6B; 16_000];
    let live_video_path = root.path().join("fixture-live.mov");
    fs::write(&live_video_path, &live_bytes).unwrap();
    let live_id = a
        .import(
            vec![
                ImportSource::Bytes {
                    bytes: png_bytes(21),
                    filename: "live.png".to_string(),
                }
                .with_live_video(live_video_path, "live.mov"),
            ],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone();
    let live_a = a.item(&live_id).unwrap();
    assert!(live_a.is_live_photo);
    assert!(live_a.live_photo_video.is_some());
    let live_a_dir = item_json_dir(&a, &live_id);
    assert!(
        live_a_dir
            .join(live_a.live_photo_video.as_deref().unwrap())
            .is_file()
    );

    // 真实远程来源视频剪藏（只登记元数据与封面，无本地下载文件）。
    let remote_id = a
        .save_video_clipping(&VideoClippingRequest {
            page_url: "https://example.test/watch/1".to_string(),
            media_url: Some("https://cdn.example.test/video.mp4".to_string()),
            title: "远程来源视频".to_string(),
            poster: Some(data_url(&png_bytes(22))),
            platform: Some("generic".to_string()),
            captured_at: None,
            duration_ms: Some(5000),
            expected_bytes: Some(123_456),
            tags: vec!["视频标签".to_string()],
            folders: Vec::new(),
            private_url: None,
        })
        .unwrap()
        .id;
    let remote_a = a.item(&remote_id).unwrap();
    assert_eq!(remote_a.kind, ItemKind::Video);
    assert!(remote_a.video_file.is_none());
    assert!(remote_a.videos[0].file.is_none());
    assert_eq!(
        remote_a.videos[0].media_url.as_deref(),
        Some("https://cdn.example.test/video.mp4")
    );
    assert!(!a.video_state(&remote_id).unwrap().ready);

    a.sync_enable().unwrap();
    b.sync_enable().unwrap();
    let push = a.sync_push(&remote).unwrap();
    assert_eq!(push.changes, 3);
    assert_eq!(push.attachments_total, 3, "只传 3 张图片，不传视频原件");

    let batch_path = remote.list("batches/").unwrap()[0].clone();
    let batch: serde_json::Value =
        serde_json::from_slice(&remote.get(&batch_path).unwrap().unwrap()).unwrap();
    let changes = batch["changes"].as_array().unwrap();
    let change_for = |id: &str| {
        changes
            .iter()
            .find(|change| change["item_id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("批次缺少条目 {id}"))
    };
    let local_change = change_for(&local_id);
    assert!(local_change["item"]["video_file"].is_null());
    assert!(local_change["item"]["source_path"].is_null());
    assert!(local_change["item"]["videos"][0]["file"].is_null());
    assert_eq!(local_change["item"]["videos"][0]["bytes"], 0);
    assert_eq!(local_change["item"]["sha256"], local_a.sha256.as_str());
    assert_eq!(local_change["item"]["bytes"], fake_video.len() as u64);
    let live_change = change_for(&live_id);
    assert!(live_change["item"]["live_photo_video"].is_null());
    assert_eq!(live_change["item"]["is_live_photo"], true);
    let remote_change = change_for(&remote_id);
    assert!(remote_change["item"]["video_file"].is_null());
    assert!(remote_change["item"]["videos"][0]["file"].is_null());
    assert_eq!(remote_change["item"]["videos"][0]["bytes"], 0);
    assert_eq!(
        remote_change["item"]["videos"][0]["media_url"],
        "https://cdn.example.test/video.mp4"
    );
    assert_eq!(
        remote_change["item"]["videos"][0]["page_url"],
        "https://example.test/watch/1"
    );
    assert!(remote_change["item"]["videos"][0]["poster"].is_string());

    let mut attachment_bytes_total = 0u64;
    for change in changes {
        for attachment in change["attachments"].as_array().unwrap() {
            let path = attachment["path"].as_str().unwrap();
            assert!(
                !path.ends_with(".mp4") && !path.ends_with(".mov"),
                "视频原件/实况伴生视频不得进入附件：{path}"
            );
            attachment_bytes_total += attachment["bytes"].as_u64().unwrap();
        }
    }
    assert!(
        attachment_bytes_total < 100_000,
        "仅应上传小图/封面，实际附件字节 {attachment_bytes_total}"
    );

    let pulled = b.sync_pull(&remote).unwrap();
    assert_eq!(pulled.items_created, 3);
    let local_b = b.item(&local_id).unwrap();
    assert_eq!(local_b.kind, ItemKind::Video);
    assert!(local_b.video_file.is_none());
    assert!(local_b.videos[0].file.is_none());
    assert_eq!(local_b.videos[0].bytes, 0);
    assert!(local_b.source_path.is_none());
    assert_eq!(local_b.sha256, local_a.sha256);
    assert_eq!(local_b.bytes, local_a.bytes);
    assert!(!b.video_state(&local_id).unwrap().ready);
    let local_b_dir = item_json_dir(&b, &local_id);
    assert!(!local_b_dir.join("files").join("original.mp4").exists());
    assert!(
        !relative_files(&local_b_dir)
            .iter()
            .any(|path| path.ends_with(".mp4"))
    );
    let poster_b = local_b.videos[0]
        .poster
        .as_deref()
        .expect("本地视频封面应同步");
    assert!(local_b_dir.join(poster_b).is_file());
    assert!(
        local_b
            .cover
            .as_deref()
            .is_some_and(|cover| local_b_dir.join(cover).is_file())
    );

    let live_b = b.item(&live_id).unwrap();
    assert!(live_b.is_live_photo);
    assert!(live_b.live_photo_video.is_none());
    let live_b_dir = item_json_dir(&b, &live_id);
    assert!(
        !relative_files(&live_b_dir)
            .iter()
            .any(|path| path.ends_with(".mov"))
    );

    let remote_b = b.item(&remote_id).unwrap();
    assert!(remote_b.video_file.is_none());
    assert!(remote_b.videos[0].file.is_none());
    assert_eq!(
        remote_b.videos[0].media_url.as_deref(),
        Some("https://cdn.example.test/video.mp4")
    );
    assert_eq!(remote_b.videos[0].page_url, "https://example.test/watch/1");
    assert_eq!(remote_b.expected_bytes, Some(123_456));
    assert_eq!(remote_b.duration_ms, 5000);
    assert!(!b.video_state(&remote_id).unwrap().ready);
    let remote_b_dir = item_json_dir(&b, &remote_id);
    let remote_poster = remote_b.videos[0].poster.as_deref().unwrap();
    assert!(remote_b_dir.join(remote_poster).is_file());

    // 远端更新标题不能丢掉本机已有的真实视频原件与实况伴生视频。
    b.patch(
        &local_id,
        &Patch {
            title: Some("远端改名不丢本地视频".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    b.patch(
        &live_id,
        &Patch {
            title: Some("远端改名不丢实况伴生".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    b.sync_push(&remote).unwrap();
    a.sync_pull(&remote).unwrap();
    let local_a_after = a.item(&local_id).unwrap();
    assert_eq!(local_a_after.title, "远端改名不丢本地视频");
    assert_eq!(
        local_a_after.video_file.as_deref(),
        local_a.video_file.as_deref()
    );
    assert_eq!(
        local_a_after.videos[0].file.as_deref(),
        local_a.videos[0].file.as_deref()
    );
    assert!(local_a_after.videos[0].bytes > 0);
    let local_a_dir = item_json_dir(&a, &local_id);
    assert!(
        local_a_dir
            .join(local_a_after.video_file.as_deref().unwrap())
            .is_file()
    );
    let live_a_after = a.item(&live_id).unwrap();
    assert_eq!(live_a_after.title, "远端改名不丢实况伴生");
    assert_eq!(
        live_a_after.live_photo_video.as_deref(),
        live_a.live_photo_video.as_deref()
    );
    assert!(
        item_json_dir(&a, &live_id)
            .join(live_a_after.live_photo_video.as_deref().unwrap())
            .is_file()
    );

    // 模拟 B 已把远程来源视频下载到本地；远端发来 videos 元数据更新时必须保留本地文件状态。
    let remote_item_before = b.item(&remote_id).unwrap();
    let video_slot_id = remote_item_before.videos[0].id.clone();
    let downloaded_rel = format!("files/videos/{video_slot_id}.mp4");
    let remote_b_dir = item_json_dir(&b, &remote_id);
    fs::create_dir_all(remote_b_dir.join("files").join("videos")).unwrap();
    fs::write(remote_b_dir.join(&downloaded_rel), vec![0x7C; 4096]).unwrap();
    let raw_path = remote_b_dir.join("item.json");
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&raw_path).unwrap()).unwrap();
    raw["video_file"] = serde_json::json!(downloaded_rel);
    raw["videos"][0]["file"] = serde_json::json!(downloaded_rel);
    raw["videos"][0]["bytes"] = serde_json::json!(4096);
    fs::write(&raw_path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    assert!(b.video_state(&remote_id).unwrap().ready);

    let create_stamp = changes
        .iter()
        .find(|change| change["item_id"] == remote_id)
        .unwrap()["change_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut remote_videos = raw["videos"].clone();
    remote_videos[0].as_object_mut().unwrap().remove("file");
    remote_videos[0]["bytes"] = serde_json::json!(0);
    remote_videos[0]["duration_ms"] = serde_json::json!(9999);
    let remote_device = "dev_remote";
    let update = serde_json::json!({
        "protocol": 2,
        "library_id": b.info().id,
        "device_id": remote_device,
        "seq": 1,
        "changes": [{
            "change_id": format!("{remote_device}-1"),
            "item_id": remote_id,
            "device_version": 1,
            "op": "update",
            "fields": { "videos": { "value": remote_videos, "base_version": create_stamp } },
            "base": { "fields": { "videos": create_stamp } }
        }]
    });
    remote
        .put(
            &format!("batches/{remote_device}/1.json"),
            &serde_json::to_vec(&update).unwrap(),
        )
        .unwrap();
    let progress = serde_json::json!({
        "protocol": 2,
        "library_id": b.info().id,
        "device_id": remote_device,
        "latest_seq": 1
    });
    remote
        .put(
            &format!("devices/{remote_device}/progress.json"),
            &serde_json::to_vec(&progress).unwrap(),
        )
        .unwrap();
    b.sync_pull(&remote).unwrap();
    let remote_after_update = b.item(&remote_id).unwrap();
    assert_eq!(remote_after_update.videos[0].duration_ms, 9999);
    assert_eq!(
        remote_after_update.video_file.as_deref(),
        Some(downloaded_rel.as_str())
    );
    assert_eq!(
        remote_after_update.videos[0].file.as_deref(),
        Some(downloaded_rel.as_str())
    );
    assert_eq!(remote_after_update.videos[0].bytes, 4096);
    assert!(b.video_state(&remote_id).unwrap().ready);
    assert_eq!(
        fs::read(remote_b_dir.join(&downloaded_rel)).unwrap().len(),
        4096
    );
}

fn relative_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(rel) = path.strip_prefix(dir) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}
