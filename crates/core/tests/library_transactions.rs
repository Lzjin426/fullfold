use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Barrier, mpsc};
use std::time::{Duration, SystemTime};

use fullfold_core::video::{VideoClippingRequest, VideoDownloadOptions, VideoError, VideoToolset};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, CoreError, Filter,
    Fullfold, Patch, ScopeFilter, Sort, meta_dir, staging_dir,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::tempdir;

fn metadata(root: &Path) -> PathBuf {
    meta_dir(root).join("library.json")
}

fn read_metadata(root: &Path) -> Value {
    serde_json::from_slice(&fs::read(metadata(root)).unwrap()).unwrap()
}

fn capture_article(backend: &Fullfold, folders: Vec<String>) -> String {
    backend
        .save_capture(&article_payload("article", folders), &mut |_| {})
        .unwrap()
        .items
        .remove(0)
}

fn article_payload(name: &str, folders: Vec<String>) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{name}"),
            title: "Transaction fixture".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# Transaction fixture\n\nFixture text.".into(),
            ..Default::default()
        }),
        tags: vec!["remove-me".into()],
        folders,
        ..Default::default()
    }
}

fn capture_named_article(backend: &Fullfold, name: &str, folder: &str) -> String {
    backend
        .save_capture(
            &article_payload(name, vec![folder.to_string()]),
            &mut |_| {},
        )
        .unwrap()
        .items
        .remove(0)
}

#[cfg(windows)]
#[test]
fn denied_trash_and_restore_rename_preserve_item_bytes_and_index() {
    use std::os::windows::fs::OpenOptionsExt;

    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let id = capture_article(&backend, vec![]);
    for trashed in [false, true] {
        let original = backend.original_path(&id).unwrap();
        let json = original
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("item.json");
        let before = fs::read(&json).unwrap();
        let hold = File::options()
            .read(true)
            .share_mode(0)
            .open(original)
            .unwrap();
        let change = || {
            if trashed {
                backend.restore(&[id.clone()])
            } else {
                backend.trash(&[id.clone()])
            }
        };
        assert!(
            change().is_err(),
            "Windows 应拒绝移动仍有独占文件句柄的目录"
        );
        assert_eq!(fs::read(json).unwrap(), before);
        assert_eq!(backend.counts().unwrap().trashed, usize::from(trashed));
        drop(hold);
        change().unwrap();
        assert_eq!(backend.counts().unwrap().trashed, usize::from(!trashed));
    }
}

#[test]
fn reopen_recovers_a_trash_move_interrupted_before_metadata_write() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let id = capture_article(&backend, vec![]);
    let original = backend.original_path(&id).unwrap();
    let source = original.parent().unwrap().parent().unwrap();
    let trash = meta_dir(root.path()).join("trash").join(&id);
    let before = fs::read(source.join("item.json")).unwrap();
    drop(backend);
    let index = Connection::open(meta_dir(root.path()).join("index.db")).unwrap();
    index
        .execute("UPDATE meta SET value='1' WHERE key='dirty'", [])
        .unwrap();
    drop(index);
    fs::rename(source, &trash).unwrap();

    let reopened = Fullfold::open(root.path()).unwrap();
    assert_eq!(reopened.counts().unwrap().trashed, 1);
    assert_eq!(fs::read(trash.join("item.json")).unwrap(), before);
    reopened.restore(&[id]).unwrap();
    assert!(original.exists());
    assert_eq!(reopened.counts().unwrap().trashed, 0);
}

fn capture_video(backend: &Fullfold) -> (String, VideoClippingRequest) {
    let request = VideoClippingRequest {
        page_url: "https://example.com/video".into(),
        captured_at: Some("2026-10-01T00:00:00Z".into()),
        ..Default::default()
    };
    let entry = backend.save_video_clipping(&request).unwrap();
    assert!(!entry.duplicate);
    (entry.id, request)
}

#[test]
fn item_edits_and_reference_cleanup_share_the_disk_lock() {
    let root = tempdir().unwrap();
    let first = Fullfold::open(root.path()).unwrap();
    let folder = first
        .create_folder_in("Clips", None, ScopeFilter::Clips)
        .unwrap();
    let id = capture_article(&first, vec![folder.id.clone()]);
    let second = Fullfold::open(root.path()).unwrap();
    let lock = File::options()
        .write(true)
        .open(meta_dir(root.path()).join("index.db-library.lock"))
        .unwrap();
    lock.lock().unwrap();
    let (started, starting) = mpsc::channel();
    let (complete, completed) = mpsc::channel();
    let edit_id = id.clone();
    let edit = std::thread::spawn(move || {
        started.send(()).unwrap();
        complete
            .send(second.patch(
                &edit_id,
                &Patch {
                    note: Some("Concurrent note".into()),
                    add_tags: vec!["keep-me".into()],
                    ..Default::default()
                },
            ))
            .unwrap();
    });
    starting.recv_timeout(Duration::from_secs(5)).unwrap();
    let bypassed_lock = completed.recv_timeout(Duration::from_millis(250)).is_ok();
    drop(lock);
    first.delete_folder(&folder.id).unwrap();
    first.delete_tag("remove-me", ScopeFilter::Clips).unwrap();
    assert!(!bypassed_lock, "item edit bypassed the library disk lock");
    completed
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    edit.join().unwrap();
    let item = first.item(&id).unwrap();
    assert_eq!(item.note, "Concurrent note");
    assert_eq!(item.tags, ["keep-me"]);
    assert!(item.folders.is_empty());
}

#[test]
fn maintenance_open_skips_a_blocked_entry_and_clears_other_pending_refs() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let folder = backend
        .create_folder_in("Clips", None, ScopeFilter::Clips)
        .unwrap();
    let healthy = capture_named_article(&backend, "healthy", &folder.id);
    let blocked = capture_named_article(&backend, "blocked", &folder.id);
    let missing = capture_named_article(&backend, "missing", &folder.id);
    let blocked_json = backend
        .original_path(&blocked)
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("item.json");
    let original = fs::read(&blocked_json).unwrap();
    let missing_dir = backend
        .original_path(&missing)
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    drop(backend);
    let index = Connection::open(meta_dir(root.path()).join("index.db")).unwrap();
    let pending = [&healthy, &blocked, &missing].map(|id| {
        let added_at = index
            .query_row("SELECT added_at FROM items WHERE id=?1", [id], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        json!([id, added_at])
    });
    drop(index);
    let moved = root.path().join("absent-from-library");
    fs::rename(&missing_dir, moved).unwrap();
    fs::write(&blocked_json, b"{temporarily broken").unwrap();
    let mut library = read_metadata(root.path());
    library["folders"] = json!([]);
    library["pending_folder_cleanup"][&folder.id] = json!({
        "folders": [&folder.id],
        "items": pending,
    });
    fs::write(metadata(root.path()), serde_json::to_vec(&library).unwrap()).unwrap();

    let backend = Fullfold::open(root.path()).unwrap();
    assert!(backend.item(&healthy).unwrap().folders.is_empty());
    assert_eq!(backend.counts().unwrap().uncategorized, 1);
    let disk = read_metadata(root.path());
    assert_eq!(
        disk["pending_folder_cleanup"][&folder.id]["items"],
        json!([pending[1]])
    );
    assert_eq!(fs::read(&blocked_json).unwrap(), b"{temporarily broken");
    assert!(backend.item(&missing).is_err());
    drop(backend);

    fs::write(blocked_json, original).unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    assert_eq!(backend.counts().unwrap().uncategorized, 2);
    assert!(backend.item(&blocked).unwrap().folders.is_empty());
    assert!(
        read_metadata(root.path())
            .get("pending_folder_cleanup")
            .is_none()
    );
}

#[test]
fn failed_folder_cleanup_is_retried_and_survives_reopening() {
    for reopen in [false, true] {
        let root = tempdir().unwrap();
        let backend = Fullfold::open(root.path()).unwrap();
        let folder = backend
            .create_folder_in("Parent", None, ScopeFilter::Clips)
            .unwrap();
        let child = backend.create_folder("Child", Some(&folder.id)).unwrap();
        let id = capture_article(&backend, vec![child.id.clone()]);
        let original = backend.original_path(&id).unwrap();
        let path = original
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("item.json");
        let before = fs::read(&path).unwrap();
        // 把目标变成目录，模拟清理时条目暂不可读写，兼容 Windows 和 Unix。
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(backend.delete_folder(&folder.id).is_err());
        let disk = read_metadata(root.path());
        assert_eq!(disk["folders"], json!([]));
        assert_eq!(
            disk["pending_folder_cleanup"][&folder.id]["folders"],
            json!([folder.id, child.id])
        );
        fs::remove_dir(&path).unwrap();
        fs::write(&path, before).unwrap();
        let backend = if reopen {
            drop(backend);
            Fullfold::open(root.path()).unwrap()
        } else {
            backend.delete_folder(&folder.id).unwrap();
            backend
        };
        assert!(
            read_metadata(root.path())
                .get("pending_folder_cleanup")
                .is_none()
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap()["folders"],
            json!([])
        );
        assert_eq!(backend.counts().unwrap().uncategorized, 1);
        backend.rescan(&mut |_| {}).unwrap();
        assert_eq!(backend.counts().unwrap().uncategorized, 1);
        assert!(backend.item(&id).unwrap().folders.is_empty());
        assert!(original.is_file());
    }
}

#[test]
fn read_only_force_download_never_touches_the_library() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let (id, _) = capture_video(&backend);
    let dir = root.path().join("2026").join("2026-10").join(&id);
    let video = dir.join("files").join("original.mp4");
    fs::write(&video, b"existing video bytes").unwrap();
    let item_json = fs::read(dir.join("item.json")).unwrap();
    let readonly = Fullfold::open_read_only(root.path()).unwrap();
    let tools = VideoToolset {
        yt_dlp: root.path().join("unused"),
        ffmpeg: root.path().join("unused"),
    };
    let result = readonly.download_video_at(
        &id,
        "v0",
        &tools,
        &VideoDownloadOptions {
            force: true,
            ..Default::default()
        },
        &AtomicBool::new(false),
        &mut |_| panic!("read-only download started"),
    );
    assert!(matches!(result, Err(VideoError::Unsupported(detail)) if detail.contains("只读")));
    assert_eq!(fs::read(video).unwrap(), b"existing video bytes");
    assert_eq!(fs::read(dir.join("item.json")).unwrap(), item_json);
    assert_eq!(fs::read_dir(dir.join("files")).unwrap().count(), 1);
}

#[test]
fn duplicate_video_capture_merges_folder_and_tag_without_hanging() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let (id, mut request) = capture_video(&backend);
    let folder = backend
        .create_folder_in("Videos", None, ScopeFilter::Clips)
        .unwrap();
    request.tags = vec!["second-save".into()];
    request.folders = vec![folder.id.clone()];
    let (complete, completed) = mpsc::channel();
    std::thread::spawn(move || {
        complete
            .send(backend.save_video_clipping(&request))
            .unwrap();
    });
    let duplicate = completed
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert!(duplicate.duplicate);
    assert_eq!(duplicate.id, id);
    let item = Fullfold::open_read_only(root.path())
        .unwrap()
        .item(&id)
        .unwrap();
    assert_eq!(item.tags, ["second-save"]);
    assert_eq!(item.folders, [folder.id]);
}

#[test]
fn clean_index_checks_the_item_schema_high_water_mark_on_both_open_paths() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let (id, _) = capture_video(&backend);
    backend.rescan(&mut |_| {}).unwrap();
    drop(backend);
    let index = Connection::open(meta_dir(root.path()).join("index.db")).unwrap();
    assert_eq!(
        index_meta(&index, "max_item_schema_version").as_deref(),
        Some("2")
    );
    assert!(Fullfold::open_read_only(root.path()).is_ok());
    assert!(Fullfold::open(root.path()).is_ok());
    let path = root
        .path()
        .join("2026")
        .join("2026-10")
        .join(id)
        .join("item.json");
    let mut item: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    item["schema_version"] = json!(u32::MAX);
    let future = serde_json::to_vec(&item).unwrap();
    fs::write(&path, &future).unwrap();
    index
        .execute(
            "UPDATE meta SET value=?1 WHERE key='max_item_schema_version'",
            [u32::MAX.to_string()],
        )
        .unwrap();
    let mut dirty = index
        .prepare("SELECT value FROM meta WHERE key='dirty'")
        .unwrap();
    assert_eq!(
        dirty.query_row([], |row| row.get::<_, String>(0)).unwrap(),
        "0"
    );
    let library = fs::read(metadata(root.path())).unwrap();
    assert!(matches!(
        Fullfold::open_read_only(root.path()),
        Err(CoreError::Unsupported(_))
    ));
    assert!(matches!(
        Fullfold::open(root.path()),
        Err(CoreError::Unsupported(_))
    ));
    assert_eq!(fs::read(path).unwrap(), future);
    assert_eq!(fs::read(metadata(root.path())).unwrap(), library);
}

fn index_meta(index: &Connection, key: &str) -> Option<String> {
    use rusqlite::OptionalExtension;
    index
        .query_row("SELECT value FROM meta WHERE key=?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .unwrap()
}

#[cfg(windows)]
#[test]
fn temporarily_unreadable_item_is_not_verified_and_returns_on_reopen() {
    use std::os::windows::fs::OpenOptionsExt;

    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let folder = backend
        .create_folder_in("Clips", None, ScopeFilter::Clips)
        .unwrap();
    let healthy = capture_named_article(&backend, "readable", &folder.id);
    let blocked = capture_named_article(&backend, "temporarily-locked", &folder.id);
    let path = backend
        .original_path(&blocked)
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("item.json");
    backend.rescan(&mut |_| {}).unwrap();
    while backend.backfill_body_step(16).unwrap() > 0 {}
    drop(backend);

    let index = Connection::open(meta_dir(root.path()).join("index.db")).unwrap();
    // 强制走一次维护重建，使被独占打开的条目进入扫描路径。
    index
        .execute("UPDATE meta SET value='1' WHERE key='dirty'", [])
        .unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let blocker = File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert!(fs::read(&path).is_err());
    let backend = Fullfold::open(root.path()).unwrap();
    assert_eq!(backend.counts().unwrap().all, 1);
    assert!(backend.item(&healthy).is_ok());
    assert_eq!(
        index_meta(&index, "item_schema_scan_incomplete").as_deref(),
        Some("1")
    );
    let stamps: i64 = index
        .query_row(
            "SELECT COUNT(*) FROM item_schema_files WHERE item_id=?1",
            [&blocked],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stamps, 0);
    assert_eq!(
        index_meta(&index, "body_backfill_done").as_deref(),
        Some("1")
    );
    assert_eq!(
        backend
            .search_groups("Fixture text", None, 10)
            .unwrap()
            .body_total,
        1
    );
    drop(backend);
    drop(blocker);

    assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), modified);
    assert_eq!(
        Fullfold::open_read_only(root.path())
            .unwrap()
            .counts()
            .unwrap()
            .all,
        2
    );
    assert_eq!(
        index_meta(&index, "item_schema_scan_incomplete").as_deref(),
        Some("1")
    );
    let backend = Fullfold::open(root.path()).unwrap();
    assert_eq!(backend.counts().unwrap().all, 2);
    assert!(backend.item(&blocked).is_ok());
    assert_eq!(
        index_meta(&index, "item_schema_scan_incomplete").as_deref(),
        Some("0")
    );
    assert_eq!(
        index_meta(&index, "body_backfill_done").as_deref(),
        Some("1")
    );
    assert_eq!(
        backend
            .search_groups("Fixture text", None, 10)
            .unwrap()
            .body_total,
        2
    );
}

#[test]
fn stale_high_schema_marker_does_not_block_compatible_items() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let (id, _) = capture_video(&backend);
    drop(backend);
    let meta = meta_dir(root.path());
    let lock = meta.join("index.db-library.lock");
    fs::remove_file(&lock).unwrap();
    let index = Connection::open(meta.join("index.db")).unwrap();
    let stale = u32::MAX.to_string();
    index
        .execute(
            "UPDATE meta SET value=?1 WHERE key='max_item_schema_version'",
            [&stale],
        )
        .unwrap();
    let path = root.path().join("2026/2026-10").join(&id).join("item.json");
    let original = fs::read(&path).unwrap();

    // 文件证据仍然完全匹配，单独过高的派生标记也必须重新验证真相源。
    let readonly = Fullfold::open_read_only(root.path()).unwrap();
    assert!(readonly.item(&id).is_ok());
    assert_eq!(
        index_meta(&index, "max_item_schema_version").as_deref(),
        Some(stale.as_str())
    );
    assert!(!lock.exists());

    let backend = Fullfold::open(root.path()).unwrap();
    assert!(backend.item(&id).is_ok());
    assert_eq!(
        index_meta(&index, "max_item_schema_version").as_deref(),
        Some("2")
    );
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn future_items_are_rejected_with_missing_or_outdated_schema_evidence() {
    for remove_marker in [true, false] {
        let root = tempdir().unwrap();
        let backend = Fullfold::open(root.path()).unwrap();
        let (id, _) = capture_video(&backend);
        drop(backend);
        let month = root.path().join("2026").join("2026-10");
        let original = month.join(&id).join("item.json");
        let mut item: Value = serde_json::from_slice(&fs::read(&original).unwrap()).unwrap();
        item["schema_version"] = json!(u32::MAX);
        let path = if remove_marker {
            let index = Connection::open(meta_dir(root.path()).join("index.db")).unwrap();
            index
                .execute("DELETE FROM meta WHERE key='max_item_schema_version'", [])
                .unwrap();
            original
        } else {
            item["id"] = json!("cap_external_future");
            let new_item = month.join("cap_external_future");
            fs::create_dir(&new_item).unwrap();
            new_item.join("item.json")
        };
        let lock_path = meta_dir(root.path()).join("index.db-library.lock");
        fs::remove_file(&lock_path).unwrap();
        let future = serde_json::to_vec(&item).unwrap();
        fs::write(&path, &future).unwrap();
        let library = fs::read(metadata(root.path())).unwrap();
        assert!(matches!(
            Fullfold::open_read_only(root.path()),
            Err(CoreError::Unsupported(_))
        ));
        assert!(!lock_path.exists());
        assert!(matches!(
            Fullfold::open(root.path()),
            Err(CoreError::Unsupported(_))
        ));
        assert_eq!(fs::read(path).unwrap(), future);
        assert_eq!(fs::read(metadata(root.path())).unwrap(), library);
    }
}

#[test]
fn verified_index_stays_hot_after_normal_item_writes() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let id = capture_article(&backend, vec![]);
    let index = Connection::open(meta_dir(root.path()).join("index.db")).unwrap();
    index
        .execute("DELETE FROM meta WHERE key='max_item_schema_version'", [])
        .unwrap();
    drop(Fullfold::open(root.path()).unwrap());
    let schema: String = index
        .query_row(
            "SELECT value FROM meta WHERE key='max_item_schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(schema, "1");
    index
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('body_backfill_cursor', '999')",
            [],
        )
        .unwrap();
    backend
        .patch(
            &id,
            &Patch {
                note: Some("Updated normally".into()),
                ..Default::default()
            },
        )
        .unwrap();
    backend.trash(&[id.clone()]).unwrap();
    backend.restore(&[id.clone()]).unwrap();
    let (_, _) = capture_video(&backend);
    drop(backend);
    drop(Fullfold::open_read_only(root.path()).unwrap());
    drop(Fullfold::open(root.path()).unwrap());
    let cursor: String = index
        .query_row(
            "SELECT value FROM meta WHERE key='body_backfill_cursor'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cursor, "999", "普通写入不应触发热开重建");
}

#[test]
fn legacy_index_rebuild_and_first_writer_share_the_same_lock() {
    let root = tempdir().unwrap();
    let writer = Fullfold::open(root.path()).unwrap();
    let id = capture_article(&writer, vec![]);
    let meta = meta_dir(root.path());
    let index = Connection::open(meta.join("index.db")).unwrap();
    index
        .execute("DELETE FROM meta WHERE key='max_item_schema_version'", [])
        .unwrap();
    index.execute("DELETE FROM item_schema_files", []).unwrap();
    drop(index);
    fs::remove_file(meta.join("index.db-library.lock")).unwrap();
    assert!(!meta.join("library.lock").exists());
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let open = scope.spawn(|| {
            barrier.wait();
            drop(Fullfold::open(root.path()).unwrap());
        });
        barrier.wait();
        writer
            .patch(
                &id,
                &Patch {
                    note: Some("First writer unique marker".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        open.join().unwrap();
    });
    let filter = Filter {
        text: "First writer unique marker".into(),
        ..Default::default()
    };
    assert_eq!(
        writer.query(&filter, Sort::AddedDesc, 0, 10).unwrap().items[0].id,
        id
    );
}

#[test]
fn capture_and_rescan_progress_can_open_the_same_library() {
    let root = tempdir().unwrap();
    let path = root.path().to_path_buf();
    let (done, result) = mpsc::channel();
    std::thread::spawn(move || {
        let backend = Fullfold::open(&path).unwrap();
        let payload = article_payload("reentrant-progress", vec![]);
        let mut count = 0;
        let mut reopen = |_| {
            Fullfold::open(&path).unwrap();
            count += 1;
        };
        let capture = backend.save_capture(&payload, &mut reopen).unwrap();
        backend
            .apply_article_recapture(
                &capture.items[0],
                &payload,
                fullfold_core::recapture::RecaptureChoice::Overwrite,
                &mut reopen,
            )
            .unwrap();
        backend.rescan(&mut reopen).unwrap();
        done.send(count).unwrap();
    });
    assert_eq!(result.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
}

#[test]
fn independent_instances_replay_disjoint_folder_and_tag_edits() {
    let root = tempdir().unwrap();
    let first = Fullfold::open(root.path()).unwrap();
    let second = Fullfold::open(root.path()).unwrap();
    let first_folder = first.create_folder("First", None).unwrap();
    let second_folder = second.create_folder("Second", None).unwrap();
    first
        .rename_folder(&first_folder.id, "First renamed")
        .unwrap();
    second
        .rename_folder(&second_folder.id, "Second renamed")
        .unwrap();
    first
        .create_tag("gallery-tag", ScopeFilter::Gallery)
        .unwrap();
    second.create_tag("clip-tag", ScopeFilter::Clips).unwrap();
    first
        .set_folder_color(&first_folder.id, Some("#123456"))
        .unwrap();

    let disk = Fullfold::open_read_only(root.path()).unwrap();
    let folder_fields = |backend: &Fullfold| {
        backend
            .folders()
            .unwrap()
            .into_iter()
            .map(|folder| {
                (
                    folder.id,
                    folder.name,
                    folder.parent,
                    folder.color,
                    folder.item_count,
                )
            })
            .collect::<Vec<_>>()
    };
    let tag_fields = |backend: &Fullfold| {
        backend
            .tags()
            .unwrap()
            .into_iter()
            .map(|tag| (tag.name, tag.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(folder_fields(&first), folder_fields(&disk));
    assert_eq!(tag_fields(&first), tag_fields(&disk));
    let raw = read_metadata(root.path());
    assert_eq!(raw["revision"], 7);
    assert_eq!(raw["folders"][0]["name"], "First renamed");
    assert_eq!(raw["folders"][0]["color"], "#123456");
    assert_eq!(raw["folders"][1]["name"], "Second renamed");
    assert_eq!(raw["clip_tags"], json!(["clip-tag"]));
    assert_eq!(raw["gallery_tags"], json!(["gallery-tag"]));
}

#[test]
fn conflicting_folder_edits_leave_disk_intact_and_refresh_for_retry() {
    let root = tempdir().unwrap();
    let first = Fullfold::open(root.path()).unwrap();
    let folder = first.create_folder("Original", None).unwrap();
    let second = Fullfold::open(root.path()).unwrap();
    first.rename_folder(&folder.id, "First edit").unwrap();
    let before = fs::read(metadata(root.path())).unwrap();
    let result = second.rename_folder(&folder.id, "Stale edit");
    assert!(matches!(result, Err(CoreError::Locked(message)) if message.contains("同一字段")));
    assert_eq!(fs::read(metadata(root.path())).unwrap(), before);
    assert_eq!(second.folders().unwrap()[0].name, "First edit");

    second.rename_folder(&folder.id, "Revised edit").unwrap();
    second.create_folder("New child", Some(&folder.id)).unwrap();
    let before = fs::read(metadata(root.path())).unwrap();
    let result = first.delete_folder(&folder.id);
    assert!(matches!(result, Err(CoreError::Locked(message)) if message.contains("子树")));
    assert_eq!(fs::read(metadata(root.path())).unwrap(), before);
}

#[test]
fn saved_tag_conflicts_are_scoped_and_idempotent_edits_do_not_commit() {
    let root = tempdir().unwrap();
    let first = Fullfold::open(root.path()).unwrap();
    let stale = Fullfold::open(root.path()).unwrap();
    first.create_tag("shared", ScopeFilter::Clips).unwrap();
    let result = stale.delete_tag("shared", ScopeFilter::Clips);
    assert!(matches!(result, Err(CoreError::Locked(message)) if message.contains("标签")));
    stale.create_tag("shared", ScopeFilter::Clips).unwrap();
    assert_eq!(read_metadata(root.path())["revision"], 1);
    stale.create_tag("shared", ScopeFilter::Gallery).unwrap();
    stale.delete_tag("shared", ScopeFilter::Clips).unwrap();
    let disk = read_metadata(root.path());
    assert_eq!(disk["revision"], 3);
    assert_eq!(disk["gallery_tags"], json!(["shared"]));
    assert_eq!(disk["clip_tags"], json!([]));
}

#[test]
fn transactions_preserve_unknown_fields_and_report_existing_schema_errors() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let folder = backend.create_folder("Folder", None).unwrap();
    drop(backend);
    let path = metadata(root.path());
    let mut legacy = read_metadata(root.path());
    legacy.as_object_mut().unwrap().remove("revision");
    legacy["future_option"] = json!({"enabled": true});
    legacy["folders"][0]["future_style"] = json!(["test"]);
    legacy["folders"][0]["parent"] = json!("missing-folder");
    fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    backend.rename_folder(&folder.id, "Repaired").unwrap();
    let mut disk = read_metadata(root.path());
    assert_eq!(disk["revision"], 1);
    assert_eq!(disk["future_option"], legacy["future_option"]);
    assert_eq!(
        disk["folders"][0]["future_style"],
        legacy["folders"][0]["future_style"]
    );
    assert_eq!(disk["folders"][0]["parent"], Value::Null);

    fs::write(&path, b"{broken").unwrap();
    assert!(matches!(
        backend.create_folder("Rejected", None),
        Err(CoreError::Corrupt(_))
    ));
    assert!(matches!(
        Fullfold::open_read_only(root.path()),
        Err(CoreError::Corrupt(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"{broken");

    disk["schema_version"] = json!(u32::MAX);
    let future = serde_json::to_vec(&disk).unwrap();
    fs::write(&path, &future).unwrap();
    assert!(matches!(
        backend.create_folder("Rejected", None),
        Err(CoreError::Unsupported(_))
    ));
    assert!(matches!(
        Fullfold::open(root.path()),
        Err(CoreError::Unsupported(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), future);

    disk["schema_version"] = legacy["schema_version"].clone();
    disk["revision"] = json!(0);
    fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();
    assert!(matches!(
        backend.create_folder("Rejected", None),
        Err(CoreError::Locked(_))
    ));
    assert_eq!(read_metadata(root.path()), disk);
}

#[test]
fn simultaneous_initialization_and_writes_publish_complete_json() {
    let root = tempdir().unwrap();
    let path = root.path();
    let start = Barrier::new(3);
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let run = |label| {
            start.wait();
            let backend = Fullfold::open_named(path, Some(label)).unwrap();
            for i in 0..12 {
                backend
                    .create_folder(&format!("{label}-{i}"), None)
                    .unwrap();
            }
            backend.info().id
        };
        let first = scope.spawn(move || run("first"));
        let second = scope.spawn(move || run("second"));
        let reader = scope.spawn(|| {
            start.wait();
            let mut revision = 0;
            while !done.load(Ordering::Acquire) {
                match fs::read(metadata(path)) {
                    Ok(bytes) => {
                        let disk: Value = serde_json::from_slice(&bytes).unwrap();
                        let current = disk["revision"].as_u64().unwrap();
                        assert!(current >= revision);
                        assert_eq!(disk["folders"].as_array().unwrap().len() as u64, current);
                        revision = current;
                    }
                    Err(error) if revision == 0 && error.kind() == std::io::ErrorKind::NotFound => {
                    }
                    Err(error) => panic!("{error}"),
                }
                std::thread::yield_now();
            }
        });
        let first = first.join();
        let second = second.join();
        done.store(true, Ordering::Release);
        reader.join().unwrap();
        assert_eq!(first.unwrap(), second.unwrap());
    });
    assert_eq!(read_metadata(path)["revision"], 24);
}

#[test]
fn read_only_preserves_staging_and_maintenance_requires_evidence() {
    let root = tempdir().unwrap();
    let path = root.path();
    drop(Fullfold::open(path).unwrap());
    let staging = staging_dir(path);
    let active = staging.join("active");
    let abandoned = staging.join("abandoned");
    let fresh = staging.join("fresh-legacy");
    let old = staging.join("old-legacy");
    let old_time = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
    for dir in [&active, &abandoned, &fresh] {
        fs::create_dir(dir).unwrap();
    }
    let lease = File::create(active.join("owner.lock")).unwrap();
    lease.set_modified(old_time).unwrap();
    lease.lock().unwrap();
    fs::write(abandoned.join("owner.lock"), b"{}").unwrap();
    File::create(&old).unwrap().set_modified(old_time).unwrap();
    let index = meta_dir(path).join("index.db");
    fs::remove_file(&index).unwrap();

    let reader = Fullfold::open_read_only(path).unwrap();
    assert!(reader.folders().unwrap().is_empty());
    assert!(matches!(
        reader.create_folder("Rejected", None),
        Err(CoreError::Unsupported(_))
    ));
    assert!(!index.exists());
    for dir in [&active, &abandoned, &fresh, &old] {
        assert!(dir.exists());
    }
    drop(reader);
    drop(Fullfold::open(path).unwrap());
    assert!(active.exists());
    assert!(fresh.exists());
    assert!(!abandoned.exists());
    assert!(!old.exists());

    lease.unlock().unwrap();
    drop(lease);
    drop(Fullfold::open(path).unwrap());
    assert!(!active.exists());
}


#[test]
fn trash_and_restore_outcomes_report_partial_progress_per_item() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let id1 = capture_named_article(&backend, "partial-one", "f");
    let id2 = capture_named_article(&backend, "partial-two", "f");
    let id3 = capture_named_article(&backend, "partial-three", "f");
    let id3_original = backend.original_path(&id3).unwrap();
    let id3_dir = id3_original.parent().unwrap().parent().unwrap().to_path_buf();

    // 第二项在回收站目标位置已有冲突目录：第一项成功，第二项失败并带回原因。
    fs::create_dir_all(meta_dir(root.path()).join("trash").join(&id2)).unwrap();
    let outcome = backend.trash_outcome(&[id1.clone(), id2.clone()]).unwrap();
    assert_eq!(outcome.succeeded, vec![id1.clone()]);
    assert_eq!(outcome.failed, 1);
    assert!(outcome.error.is_some());

    // 第三项进入回收站后，原位置被占：恢复第一项成功，第三项失败且不抹掉已完成项。
    backend.trash(&[id3.clone()]).unwrap();
    fs::create_dir_all(&id3_dir).unwrap();
    fs::write(id3_dir.join("blocker"), b"x").unwrap();
    let restored = backend.restore_outcome(&[id1.clone(), id3.clone()]).unwrap();
    assert_eq!(restored.succeeded, vec![id1.clone()]);
    assert_eq!(restored.failed, 1);
    assert!(restored.error.is_some());
    assert!(backend.original_path(&id1).unwrap().exists());
    assert!(meta_dir(root.path()).join("trash").join(&id3).join("item.json").exists());
}
