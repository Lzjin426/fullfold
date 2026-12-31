//! 同步核心回归：两个真实隔离 Fullfold 临时图库经本地目录远端往返。
//!
//! 所有图库与远端都创建在 `tempfile` 临时目录内，不接触真实用户图库、设置或网络。

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use fullfold_core::sync::{BoundedObject, ConditionalPut, LocalDirStorage, PushReport, SyncStorage};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureReport,
    CaptureSource, CoreError, Filter, Fullfold, ImportSource, ItemKind, Patch, ScopeFilter, Sort,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(12, 12);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 7),
            seed.wrapping_add(y as u8 * 11),
            160,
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

struct Pair {
    a: Fullfold,
    b: Fullfold,
    lib_a: PathBuf,
    lib_b: PathBuf,
    remote_dir: PathBuf,
    remote: LocalDirStorage,
}

fn open_clone_of(lib_a: &Path, target: &Path) -> Fullfold {
    let meta = target.join(".fullfold");
    fs::create_dir_all(&meta).unwrap();
    fs::copy(
        lib_a.join(".fullfold").join("library.json"),
        meta.join("library.json"),
    )
    .unwrap();
    Fullfold::open(target).unwrap()
}

fn open_pair(root: &Path) -> Pair {
    let lib_a = root.join("lib_a");
    let lib_b = root.join("lib_b");
    let a = Fullfold::open(&lib_a).unwrap();
    fs::create_dir_all(lib_b.join(".fullfold")).unwrap();
    fs::copy(
        lib_a.join(".fullfold").join("library.json"),
        lib_b.join(".fullfold").join("library.json"),
    )
    .unwrap();
    let b = Fullfold::open(&lib_b).unwrap();
    let remote_dir = root.join("remote");
    let remote = LocalDirStorage::new(&remote_dir);
    Pair {
        a,
        b,
        lib_a,
        lib_b,
        remote_dir,
        remote,
    }
}

fn enable_pair(pair: &Pair) {
    let sa = pair.a.sync_enable().unwrap();
    let sb = pair.b.sync_enable().unwrap();
    assert!(sa.enabled && sb.enabled);
    assert_ne!(sa.device_id, sb.device_id);
}

fn import_png(library: &Fullfold, name: &str, bytes: Vec<u8>) -> String {
    let report = library
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: name.to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.imported, 1);
    assert_eq!(report.imported_ids.len(), 1);
    report.imported_ids[0].clone()
}

fn active_count(library: &Fullfold) -> usize {
    library
        .query(&Filter::default(), Sort::AddedDesc, 0, 50)
        .unwrap()
        .items
        .len()
}

fn sync_initial(pair: &Pair, png: Vec<u8>) -> String {
    enable_pair(pair);
    let id = import_png(&pair.a, "sample.png", png);
    let push = pair.a.sync_push(&pair.remote).unwrap();
    assert_eq!(push.seq, Some(1));
    assert_eq!(push.changes, 1);
    let pull = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(pull.items_created, 1);
    id
}

struct ProbeStorage<'a> {
    inner: &'a LocalDirStorage,
    gets: RefCell<Vec<String>>,
    puts: RefCell<Vec<String>>,
    lists: RefCell<Vec<String>>,
}

impl<'a> ProbeStorage<'a> {
    fn new(inner: &'a LocalDirStorage) -> Self {
        Self {
            inner,
            gets: RefCell::new(Vec::new()),
            puts: RefCell::new(Vec::new()),
            lists: RefCell::new(Vec::new()),
        }
    }
}

impl ProbeStorage<'_> {
    fn attachment_ops(&self) -> usize {
        self.gets
            .borrow()
            .iter()
            .chain(self.puts.borrow().iter())
            .filter(|key| key.starts_with("attachments/"))
            .count()
    }

    fn clear(&self) {
        self.gets.borrow_mut().clear();
        self.puts.borrow_mut().clear();
        self.lists.borrow_mut().clear();
    }
}

impl SyncStorage for ProbeStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.gets.borrow_mut().push(key.to_string());
        self.inner.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.gets.borrow_mut().push(key.to_string());
        self.inner.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.puts.borrow_mut().push(key.to_string());
        self.inner.put(key, bytes)
    }

    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.lists.borrow_mut().push(prefix.to_string());
        self.inner.list(prefix)
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        let outcome = self.inner.put_if_version(key, bytes, expected_version)?;
        if matches!(outcome, ConditionalPut::Written { .. }) {
            self.puts.borrow_mut().push(key.to_string());
        }
        Ok(outcome)
    }
}

struct FaultyStorage<'a> {
    inner: &'a LocalDirStorage,
    key_fragment: &'static str,
    fail_after_write: bool,
    failed: Cell<bool>,
}

impl SyncStorage for FaultyStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        if !self.failed.get() && key.contains(self.key_fragment) {
            self.failed.set(true);
            if self.fail_after_write {
                self.inner.put(key, bytes)?;
            }
            return Err(CoreError::Io(std::io::Error::other(
                "injected sync storage fault",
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

struct FailNthStorage<'a> {
    inner: &'a LocalDirStorage,
    fragment: &'static str,
    fail_at: usize,
    seen: Cell<usize>,
}

impl SyncStorage for FailNthStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        if key.contains(self.fragment) {
            let seen = self.seen.get();
            if seen == self.fail_at {
                return Err(CoreError::Io(std::io::Error::other(
                    "injected nth sync storage fault",
                )));
            }
            self.seen.set(seen + 1);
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

fn state_db_path(lib_dir: &Path) -> PathBuf {
    lib_dir.join(".fullfold").join("sync").join("state.db")
}

fn open_state_db(lib_dir: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(state_db_path(lib_dir)).unwrap()
}

fn item_dir_of(library: &Fullfold, id: &str) -> PathBuf {
    let file = library.original_path(&id.to_string()).unwrap();
    file.parent().unwrap().parent().unwrap().to_path_buf()
}

fn rewrite_item_title(item_dir: &Path, title: &str) {
    let path = item_dir.join("item.json");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value["title"] = serde_json::json!(title);
    fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

fn insert_dirty(lib_dir: &Path, item_id: &str) {
    open_state_db(lib_dir)
        .execute("INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)", [item_id])
        .unwrap();
}

fn set_device_id(lib_dir: &Path, device_id: &str) {
    open_state_db(lib_dir)
        .execute(
            "UPDATE meta SET value=?1 WHERE key='device_id'",
            [device_id],
        )
        .unwrap();
}

fn count_rows(lib_dir: &Path, sql: &str) -> i64 {
    open_state_db(lib_dir)
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

#[test]
fn roundtrip_rename_does_not_reupload_original_and_no_echo() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let png = png_bytes(10);
    let id = import_png(&pair.a, "sample.png", png.clone());
    assert_eq!(pair.a.sync_status().unwrap().pending_changes, 1);

    let probe = ProbeStorage::new(&pair.remote);
    let first = pair.a.sync_push(&probe).unwrap();
    assert_eq!(first.seq, Some(1));
    assert_eq!(first.changes, 1);
    assert_eq!(first.attachments_total, 1);
    assert_eq!(first.attachments_uploaded, 1);
    assert_eq!(probe.attachment_ops(), 2); // put + 不存在性检查/校验

    probe.clear();
    pair.a
        .patch(
            &id,
            &Patch {
                title: Some("第一次改名".to_string()),
                tags: Some(vec!["alpha".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(pair.a.sync_status().unwrap().pending_changes, 1);
    let rename_push = pair.a.sync_push(&probe).unwrap();
    assert_eq!(rename_push.seq, Some(2));
    assert_eq!(rename_push.changes, 1);
    assert_eq!(rename_push.attachments_total, 0);
    assert_eq!(rename_push.attachments_uploaded, 0);
    assert_eq!(probe.attachment_ops(), 0, "改名不应触碰远端附件");
    assert_eq!(pair.remote.list("attachments/").unwrap().len(), 1);

    let pull = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(pull.batches, 2);
    assert_eq!(pull.changes, 2);
    assert_eq!(pull.items_created, 1);
    assert_eq!(pull.conflicts, 0);
    let item_b = pair.b.item(&id).unwrap();
    assert_eq!(item_b.title, "第一次改名");
    assert_eq!(item_b.tags, vec!["alpha".to_string()]);
    assert_eq!(item_b.deleted_at, None);
    assert_eq!(
        fs::read(pair.b.original_path(&id).unwrap()).unwrap(),
        png,
        "远端应用后原件字节应完整一致"
    );
    let push_b = pair.b.sync_push(&pair.remote).unwrap();
    assert_eq!(
        push_b,
        PushReport::default(),
        "远端应用不应回声产生待发批次"
    );
    assert_eq!(pair.b.sync_status().unwrap().pending_changes, 0);

    let repeat = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(repeat.batches, 0);
    assert_eq!(repeat.changes, 0);
    assert_eq!(active_count(&pair.b), 1);
    assert_eq!(fs::read(pair.b.original_path(&id).unwrap()).unwrap(), png);
}

#[test]
fn offline_title_and_tags_from_two_devices_merge_cleanly() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = sync_initial(&pair, png_bytes(20));

    pair.a
        .patch(
            &id,
            &Patch {
                title: Some("A设备改的标题".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                tags: Some(vec!["beta".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();

    // 两台设备各自独立递增批次：A 是 2，B 是 1。
    let push_a = pair.a.sync_push(&pair.remote).unwrap();
    let push_b = pair.b.sync_push(&pair.remote).unwrap();
    assert_eq!(push_a.seq, Some(2));
    assert_eq!(push_b.seq, Some(1));
    let keys = pair.remote.list("batches/").unwrap();
    assert_eq!(
        keys.len(),
        3,
        "创建 1 批 + A 改名 1 批 + B 打标签 1 批：{keys:?}"
    );

    let pull_a = pair.a.sync_pull(&pair.remote).unwrap();
    let pull_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(pull_a.conflicts, 0);
    assert_eq!(pull_b.conflicts, 0);
    for library in [&pair.a, &pair.b] {
        let item = library.item(&id).unwrap();
        assert_eq!(item.title, "A设备改的标题");
        assert_eq!(item.tags, vec!["beta".to_string()]);
    }
    assert_eq!(pair.a.sync_status().unwrap().pending_changes, 0);
    assert_eq!(pair.b.sync_status().unwrap().pending_changes, 0);
}

#[test]
fn same_field_conflict_preserves_both_and_converges_idempotently() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = sync_initial(&pair, png_bytes(30));

    pair.a
        .patch(
            &id,
            &Patch {
                title: Some("Alpha".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                title: Some("Beta".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();

    let pull_a = pair.a.sync_pull(&pair.remote).unwrap();
    let pull_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pull_a.conflicts >= 1);
    assert!(pull_b.conflicts >= 1);
    let title_a = pair.a.item(&id).unwrap().title;
    let title_b = pair.b.item(&id).unwrap().title;
    assert_eq!(title_a, title_b, "冲突合并必须可交换且收敛");
    assert!(
        title_a.contains("Alpha") && title_a.contains("Beta"),
        "{title_a}"
    );

    // 重复拉取不应重复追加冲突文本，也不应产生重复条目。
    assert_eq!(pair.a.sync_pull(&pair.remote).unwrap().changes, 0);
    assert_eq!(pair.a.item(&id).unwrap().title, title_a);
    assert_eq!(active_count(&pair.a), 1);
    assert_eq!(active_count(&pair.b), 1);

    // 让冲突合并结果在设备间收敛落地，再确认没有残留待发变更。
    let push_a = pair.a.sync_push(&pair.remote).unwrap();
    assert_eq!(push_a.seq, Some(3));
    pair.b.sync_pull(&pair.remote).unwrap();
    let push_b = pair.b.sync_push(&pair.remote).unwrap();
    assert_eq!(push_b.seq, None);
    assert_eq!(pair.a.item(&id).unwrap().title, title_a);
    assert_eq!(pair.b.item(&id).unwrap().title, title_a);
    assert_eq!(pair.a.sync_status().unwrap().pending_changes, 0);
    assert_eq!(pair.b.sync_status().unwrap().pending_changes, 0);
    // 再拉一次仍幂等。
    assert_eq!(pair.a.sync_pull(&pair.remote).unwrap().changes, 0);
    assert_eq!(pair.b.sync_pull(&pair.remote).unwrap().changes, 0);

    // 同字段标签冲突：双方标签并集保留，不丢失任一方可读标签。
    pair.a
        .patch(
            &id,
            &Patch {
                tags: Some(vec!["from-a".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                tags: Some(vec!["from-b".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();
    let tag_pull_a = pair.a.sync_pull(&pair.remote).unwrap();
    let tag_pull_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(tag_pull_a.conflicts >= 1);
    assert!(tag_pull_b.conflicts >= 1);
    let tags_a = pair.a.item(&id).unwrap().tags;
    let tags_b = pair.b.item(&id).unwrap().tags;
    assert_eq!(tags_a, tags_b);
    assert!(tags_a.contains(&"from-a".to_string()));
    assert!(tags_a.contains(&"from-b".to_string()));
}

#[test]
fn trash_restore_roundtrip_and_delete_edit_keeps_draft() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = sync_initial(&pair, png_bytes(40));

    // 正常回收 → 远端同步 → 恢复 → 远端同步。
    pair.a.trash(std::slice::from_ref(&id)).unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pair.b.trash_snapshot().unwrap().contains_key(&id));
    assert_eq!(active_count(&pair.b), 0);
    pair.b.restore(std::slice::from_ref(&id)).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();
    pair.a.sync_pull(&pair.remote).unwrap();
    assert!(pair.a.trash_snapshot().unwrap().is_empty());
    assert_eq!(pair.a.item(&id).unwrap().deleted_at, None);
    assert_eq!(active_count(&pair.a), 1);

    // 并发：A 删除，B 改标题；两边都推送后再互相拉取，稿子必须保留可读。
    pair.a.trash(std::slice::from_ref(&id)).unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                title: Some("Draft kept".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();
    let pull_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pull_b.conflicts >= 1);
    assert_eq!(
        pair.b.item(&id).unwrap().deleted_at,
        None,
        "删改冲突应保留稿件"
    );
    assert_eq!(pair.b.item(&id).unwrap().title, "Draft kept");
    pair.a.sync_pull(&pair.remote).unwrap();
    // B 把保稿结果推回，A 也应恢复可读。
    pair.b.sync_push(&pair.remote).unwrap();
    pair.a.sync_pull(&pair.remote).unwrap();
    for library in [&pair.a, &pair.b] {
        let item = library.item(&id).unwrap();
        assert_eq!(item.deleted_at, None);
        assert_eq!(item.title, "Draft kept");
        assert!(library.trash_snapshot().unwrap().is_empty());
    }
}

#[test]
fn interrupted_push_resumes_same_batch_after_reopen() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let id = import_png(&pair.a, "interrupted.png", png_bytes(50));
    let faulty = FaultyStorage {
        inner: &pair.remote,
        key_fragment: "attachments/",
        fail_after_write: false,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&faulty).is_err());
    assert!(
        pair.remote.list("batches/").unwrap().is_empty(),
        "附件未完整上传前不得发布批次"
    );
    assert_eq!(pair.a.sync_status().unwrap().inflight_seq, Some(1));

    let Pair {
        a,
        b,
        lib_a,
        remote,
        ..
    } = pair;
    drop(a);
    let reopened = Fullfold::open(&lib_a).unwrap();
    let status = reopened.sync_status().unwrap();
    assert!(status.enabled);
    assert_eq!(status.inflight_seq, Some(1));
    let resumed = reopened.sync_push(&remote).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.seq, Some(1));
    assert_eq!(resumed.changes, 1);
    assert_eq!(resumed.attachments_uploaded, 1);
    assert_eq!(remote.list("batches/").unwrap().len(), 1);
    assert_eq!(reopened.sync_status().unwrap().pending_changes, 0);

    let pull = b.sync_pull(&remote).unwrap();
    assert_eq!(pull.items_created, 1);
    assert_eq!(b.item(&id).unwrap().title, "interrupted");
}

#[test]
fn crash_after_batch_publish_is_idempotent_on_resume() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let id = import_png(&pair.a, "published.png", png_bytes(55));
    let faulty = FaultyStorage {
        inner: &pair.remote,
        key_fragment: "batches/",
        fail_after_write: true,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&faulty).is_err());
    assert_eq!(
        pair.remote.list("batches/").unwrap().len(),
        1,
        "批次已写入远端"
    );
    let Pair {
        a,
        b,
        lib_a,
        remote,
        ..
    } = pair;
    drop(a);
    let reopened = Fullfold::open(&lib_a).unwrap();
    let resumed = reopened.sync_push(&remote).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.seq, Some(1));
    assert_eq!(resumed.attachments_uploaded, 0);
    assert_eq!(
        remote.list("batches/").unwrap().len(),
        1,
        "不得重复发布同序号批次"
    );
    let pull = b.sync_pull(&remote).unwrap();
    assert_eq!(pull.items_created, 1);
    assert_eq!(b.item(&id).unwrap().title, "published");
}

#[test]
fn rejects_wrong_library_higher_protocol_and_bad_attachments_or_paths() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let png = png_bytes(60);
    let id = import_png(&pair.a, "sample.png", png.clone());
    pair.a.sync_push(&pair.remote).unwrap();

    // 1) 错误库身份：既不能推也不能拉。
    let wrong_dir = root.path().join("lib_wrong");
    let wrong = Fullfold::open(&wrong_dir).unwrap();
    wrong.sync_enable().unwrap();
    import_png(&wrong, "other.png", png_bytes(61));
    let before_keys = pair.remote.list("batches/").unwrap();
    let push_wrong = wrong.sync_push(&pair.remote);
    assert!(push_wrong.is_err(), "错误库推送应被拒绝");
    let err = wrong.sync_pull(&pair.remote).unwrap_err().to_string();
    assert!(err.contains("图库身份"), "{err}");
    assert_eq!(pair.remote.list("batches/").unwrap(), before_keys);

    // 2) 远端协议版本过高（高于本机支持上限）：拒绝读取与写入。
    let header_path = pair.remote_dir.join("library.json");
    let header_backup = fs::read(&header_path).unwrap();
    let mut header: serde_json::Value = serde_json::from_slice(&header_backup).unwrap();
    header["protocol"] = serde_json::json!(99);
    fs::write(&header_path, serde_json::to_vec(&header).unwrap()).unwrap();
    let pull_high = pair.b.sync_pull(&pair.remote).unwrap_err().to_string();
    assert!(pull_high.contains("协议版本过高"), "{pull_high}");
    assert!(pair.a.sync_push(&pair.remote).is_err());
    fs::write(&header_path, &header_backup).unwrap();

    // 3) 缺失/损坏附件必须拒绝，且不得留下半成品条目。
    let attachment_keys = pair.remote.list("attachments/").unwrap();
    assert_eq!(attachment_keys.len(), 1);
    let attachment_path = pair.remote_dir.join(&attachment_keys[0]);
    let attachment_backup = fs::read(&attachment_path).unwrap();
    let device_d_dir = root.path().join("lib_d");
    let device_d = open_clone_of(&pair.lib_a, &device_d_dir);
    device_d.sync_enable().unwrap();

    fs::remove_file(&attachment_path).unwrap();
    let missing = device_d.sync_pull(&pair.remote).unwrap_err().to_string();
    assert!(missing.contains("缺失附件"), "{missing}");
    assert_eq!(active_count(&device_d), 0);

    fs::write(&attachment_path, b"corrupted-bytes").unwrap();
    let corrupt = device_d.sync_pull(&pair.remote).unwrap_err().to_string();
    assert!(corrupt.contains("附件损坏"), "{corrupt}");
    assert_eq!(active_count(&device_d), 0);

    fs::write(&attachment_path, &attachment_backup).unwrap();
    let pull_d = device_d.sync_pull(&pair.remote).unwrap();
    assert_eq!(pull_d.items_created, 1);
    assert_eq!(fs::read(device_d.original_path(&id).unwrap()).unwrap(), png);

    // 4) 越界附件路径与错误批次库身份必须拒绝。
    let batch_keys = pair.remote.list("batches/").unwrap();
    let batch_path = pair.remote_dir.join(&batch_keys[0]);
    let batch_backup = fs::read(&batch_path).unwrap();
    let device_e_dir = root.path().join("lib_e");
    let device_e = open_clone_of(&pair.lib_a, &device_e_dir);
    device_e.sync_enable().unwrap();

    let mut batch: serde_json::Value = serde_json::from_slice(&batch_backup).unwrap();
    batch["changes"][0]["attachments"][0]["path"] = serde_json::json!("../escape.png");
    fs::write(&batch_path, serde_json::to_vec(&batch).unwrap()).unwrap();
    let path_err = device_e.sync_pull(&pair.remote).unwrap_err().to_string();
    assert!(path_err.contains("路径越界"), "{path_err}");
    assert_eq!(active_count(&device_e), 0);
    assert!(!root.path().join("escape.png").exists());

    batch["changes"][0]["attachments"][0]["path"] = serde_json::json!("files/original.png");
    batch["library_id"] = serde_json::json!("lib_other");
    fs::write(&batch_path, serde_json::to_vec(&batch).unwrap()).unwrap();
    let identity_err = device_e.sync_pull(&pair.remote).unwrap_err().to_string();
    assert!(identity_err.contains("图库身份"), "{identity_err}");
    assert_eq!(active_count(&device_e), 0);

    batch["library_id"] =
        serde_json::from_slice::<serde_json::Value>(&batch_backup).unwrap()["library_id"].clone();
    fs::write(&batch_path, &batch_backup).unwrap();
    assert_eq!(device_e.sync_pull(&pair.remote).unwrap().items_created, 1);
}

#[test]
fn ordinary_library_without_enable_is_completely_untouched() {
    let root = tempfile::tempdir().unwrap();
    let plain = Fullfold::open(root.path().join("plain")).unwrap();
    let id = import_png(&plain, "plain.png", png_bytes(70));
    plain
        .patch(
            &id,
            &Patch {
                title: Some("普通图库标题".to_string()),
                tags: Some(vec!["plain".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();
    plain.trash(std::slice::from_ref(&id)).unwrap();
    plain.restore(std::slice::from_ref(&id)).unwrap();

    let meta = root.path().join("plain").join(".fullfold");
    assert!(!meta.join("sync").exists(), "未启用时不得创建同步目录");
    assert!(!plain.sync_status().unwrap().enabled);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    assert!(plain.sync_push(&remote).is_err());
    assert!(!meta.join("sync").exists());
    assert!(remote.list("").unwrap().is_empty());
    let item = plain.item(&id).unwrap();
    assert_eq!(item.title, "普通图库标题");
    assert_eq!(item.tags, vec!["plain".to_string()]);
    assert_eq!(item.deleted_at, None);
    assert_eq!(item.kind, ItemKind::Image);
    assert_eq!(active_count(&plain), 1);
}

#[test]
fn captured_clip_with_image_syncs_to_second_library() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let png = png_bytes(80);
    let data_url = format!("data:image/png;base64,{}", base64_encode(&png));
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.test/article".to_string(),
            title: "示例页面".to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.test/image.png".to_string(),
            alt: "剪藏配图".to_string(),
            data_base64: Some(data_url),
            ..Default::default()
        }],
        tags: vec!["clip".to_string()],
        ..Default::default()
    };
    let report: CaptureReport = pair.a.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.items.len(), 1);
    let id = report.items[0].clone();
    let push = pair.a.sync_push(&pair.remote).unwrap();
    assert_eq!(push.seq, Some(1));
    assert!(push.attachments_total >= 1);
    let pull = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(pull.items_created, 1);
    let item_b = pair.b.item(&id).unwrap();
    assert_eq!(item_b.title, "剪藏配图");
    assert_eq!(item_b.kind, ItemKind::Image);
    assert_eq!(item_b.tags, vec!["clip".to_string()]);
    assert_eq!(fs::read(pair.b.original_path(&id).unwrap()).unwrap(), png);
}

#[test]
fn local_state_is_per_item_and_consumed_batches_are_not_listed_or_requested() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let png = png_bytes(101);
    let id = import_png(&pair.a, "local.png", png.clone());

    // 首次创建：附件必须在批次与设备进度之前完整上传。
    let first_probe = ProbeStorage::new(&pair.remote);
    let first = pair.a.sync_push(&first_probe).unwrap();
    assert_eq!(first.seq, Some(1));
    {
        let puts = first_probe.puts.borrow();
        let att = puts
            .iter()
            .position(|key| key.starts_with("attachments/"))
            .expect("应上传附件");
        let batch = puts
            .iter()
            .position(|key| key.starts_with("batches/"))
            .expect("应发布批次");
        let progress = puts
            .iter()
            .position(|key| key.starts_with("devices/"))
            .expect("应发布设备进度");
        assert!(att < batch && batch < progress, "发布顺序错误：{puts:?}");
    }

    // 在 A/B 状态库放入与目标条目无关的坏基线行：按 ID 存储不得解析它。
    for lib in [&pair.lib_a, &pair.lib_b] {
        open_state_db(lib)
            .execute(
                "INSERT OR REPLACE INTO baseline(item_id, body) VALUES('cap_unrelated', 'not-json{{')",
                [],
            )
            .unwrap();
    }

    let device_a = pair.a.sync_status().unwrap().device_id.unwrap();
    pair.a
        .patch(
            &id,
            &Patch {
                title: Some("局部改名".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let rename_probe = ProbeStorage::new(&pair.remote);
    let rename = pair.a.sync_push(&rename_probe).unwrap();
    assert_eq!(rename.seq, Some(2));
    assert_eq!(rename.attachments_total, 0);
    assert_eq!(rename.attachments_uploaded, 0);
    {
        let gets = rename_probe.gets.borrow();
        assert!(
            gets.iter().all(|key| !key.starts_with("attachments/")),
            "改名不应读取远端附件：{gets:?}"
        );
        let puts = rename_probe.puts.borrow();
        assert!(puts.iter().all(|key| !key.starts_with("attachments/")));
        let batch = puts
            .iter()
            .position(|key| key.starts_with("batches/"))
            .unwrap();
        let progress = puts
            .iter()
            .position(|key| key.starts_with("devices/"))
            .unwrap();
        assert!(batch < progress, "必须先批次后进度：{puts:?}");
    }

    let pulled = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(pulled.changes, 2);
    assert_eq!(pair.b.item(&id).unwrap().title, "局部改名");

    // 已消费后重复拉取：只列 devices/，不请求旧批次与附件。
    let repeat_probe = ProbeStorage::new(&pair.remote);
    let repeat = pair.b.sync_pull(&repeat_probe).unwrap();
    assert_eq!(repeat.batches, 0);
    assert_eq!(*repeat_probe.lists.borrow(), vec!["devices/".to_string()]);
    assert!(
        repeat_probe
            .gets
            .borrow()
            .iter()
            .all(|key| { !key.starts_with("batches/") && !key.starts_with("attachments/") })
    );

    // 干扰已消费批次（删掉旧批次并放假文件名）仍不影响重复拉取。
    fs::remove_file(pair.remote_dir.join(format!("batches/{device_a}/2.json"))).unwrap();
    fs::write(pair.remote_dir.join("batches").join("bad key"), b"garbage").unwrap();
    let after_interference = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(after_interference.batches, 0);
    assert_eq!(pair.b.item(&id).unwrap().title, "局部改名");

    // 无变更推送：不读无关条目、不写任何远端对象。
    let noop_probe = ProbeStorage::new(&pair.remote);
    assert_eq!(
        pair.a.sync_push(&noop_probe).unwrap(),
        PushReport::default()
    );
    assert!(noop_probe.puts.borrow().is_empty());
    assert!(
        noop_probe
            .gets
            .borrow()
            .iter()
            .all(|key| key == "library.json"),
        "无变更推送不应触碰批次或附件：{:?}",
        noop_probe.gets.borrow()
    );

    let bogus: String = open_state_db(&pair.lib_a)
        .query_row(
            "SELECT body FROM baseline WHERE item_id = 'cap_unrelated'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(bogus, "not-json{{");
}

#[test]
fn first_enable_queues_existing_images_and_repeat_enable_is_idempotent() {
    let root = tempfile::tempdir().unwrap();
    let lib_a = root.path().join("lib_a");
    let lib_b = root.path().join("lib_b");
    let png = png_bytes(102);
    let a = Fullfold::open(&lib_a).unwrap();
    let id = import_png(&a, "existing.png", png.clone());
    assert!(!state_db_path(&lib_a).exists());

    let first = a.sync_enable().unwrap();
    assert_eq!(first.pending_changes, 1);
    let again = a.sync_enable().unwrap();
    assert_eq!(again.pending_changes, 1);
    assert_eq!(again.device_id, first.device_id);

    let remote = LocalDirStorage::new(root.path().join("remote"));
    let probe = ProbeStorage::new(&remote);
    let push = a.sync_push(&probe).unwrap();
    assert_eq!(push.seq, Some(1));
    assert_eq!(push.changes, 1);
    assert_eq!(push.attachments_uploaded, 1);
    let keys_before = (
        remote.list("devices/").unwrap().len(),
        remote.list("batches/").unwrap().len(),
        remote.list("attachments/").unwrap().len(),
    );
    probe.clear();

    let third = a.sync_enable().unwrap();
    assert_eq!(third.pending_changes, 0);
    assert_eq!(third.device_id, first.device_id);
    assert_eq!(a.sync_push(&remote).unwrap(), PushReport::default());
    assert!(probe.puts.borrow().is_empty());
    let keys_after = (
        remote.list("devices/").unwrap().len(),
        remote.list("batches/").unwrap().len(),
        remote.list("attachments/").unwrap().len(),
    );
    assert_eq!(keys_before, keys_after, "重复启用不得重传");

    let b = open_clone_of(&lib_a, &lib_b);
    assert_eq!(b.sync_enable().unwrap().pending_changes, 0);
    let pull = b.sync_pull(&remote).unwrap();
    assert_eq!(pull.items_created, 1);
    assert_eq!(b.item(&id).unwrap().title, "existing");
    assert_eq!(fs::read(b.original_path(&id).unwrap()).unwrap(), png);
}

#[test]
fn dirty_id_recovery_after_crash_and_failed_operations_do_not_leak() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = sync_initial(&pair, png_bytes(103));
    let Pair {
        a,
        b,
        lib_a,
        remote,
        ..
    } = pair;

    // 真相源 item.json 已改但钩子尚未归档：脏 ID 让下一次推送按 ID 恢复。
    let item_dir = item_dir_of(&a, &id);
    rewrite_item_title(&item_dir, "崩溃恢复标题");
    insert_dirty(&lib_a, &id);
    let push = a.sync_push(&remote).unwrap();
    assert_eq!(push.seq, Some(2));
    assert_eq!(push.changes, 1);
    assert_eq!(count_rows(&lib_a, "SELECT COUNT(*) FROM dirty"), 0);
    b.sync_pull(&remote).unwrap();
    assert_eq!(b.item(&id).unwrap().title, "崩溃恢复标题");

    // 重开图库时也能按脏 ID 恢复。
    rewrite_item_title(&item_dir, "重开恢复标题");
    insert_dirty(&lib_a, &id);
    drop(a);
    let a = Fullfold::open(&lib_a).unwrap();
    assert_eq!(a.sync_status().unwrap().pending_changes, 1);
    let push = a.sync_push(&remote).unwrap();
    assert_eq!(push.seq, Some(3));
    b.sync_pull(&remote).unwrap();
    assert_eq!(b.item(&id).unwrap().title, "重开恢复标题");

    // 失败操作不得误传：校验失败发生在写真相源之前，不产生待发也不留脏 ID。
    assert!(
        a.patch(
            &id,
            &Patch {
                folders: Some(vec!["fld_missing".to_string()]),
                ..Default::default()
            },
        )
        .is_err()
    );
    assert_eq!(a.sync_status().unwrap().pending_changes, 0);
    assert_eq!(count_rows(&lib_a, "SELECT COUNT(*) FROM dirty"), 0);
    let batches_before = remote.list("batches/").unwrap().len();
    assert_eq!(a.sync_push(&remote).unwrap().seq, None);
    assert_eq!(remote.list("batches/").unwrap().len(), batches_before);

    // 失败留下的脏 ID（目标不存在，或条目未真正变化）恢复后无待发、不入批次。
    insert_dirty(&lib_a, "cap_missing");
    insert_dirty(&lib_a, &id);
    assert_eq!(a.sync_push(&remote).unwrap().seq, None);
    assert_eq!(remote.list("batches/").unwrap().len(), batches_before);
    assert_eq!(count_rows(&lib_a, "SELECT COUNT(*) FROM dirty"), 0);

    // 新建条目在真相源发布后、钩子归档前崩溃：按 ID 恢复创建与附件。
    let new_id = import_png(&a, "recovered.png", png_bytes(104));
    open_state_db(&lib_a)
        .execute("DELETE FROM pending WHERE item_id = ?1", [&new_id])
        .unwrap();
    insert_dirty(&lib_a, &new_id);
    let push = a.sync_push(&remote).unwrap();
    assert_eq!(push.seq, Some(4));
    assert_eq!(push.changes, 1);
    assert_eq!(push.attachments_total, 1);
    b.sync_pull(&remote).unwrap();
    assert_eq!(b.item(&new_id).unwrap().title, "recovered");
}

#[test]
fn third_device_converges_when_rename_batch_precedes_create() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    // 固定设备顺序，让改名设备（dev_aaa）排在创建设备（dev_zzz）之前。
    set_device_id(&pair.lib_a, "dev_zzz");
    set_device_id(&pair.lib_b, "dev_aaa");

    let id = import_png(&pair.a, "ordered.png", png_bytes(105));
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                title: Some("B改名".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let push_b = pair.b.sync_push(&pair.remote).unwrap();
    assert_eq!(push_b.seq, Some(1));
    let device_keys = pair.remote.list("devices/").unwrap();
    assert_eq!(
        device_keys,
        vec![
            "devices/dev_aaa/progress.json".to_string(),
            "devices/dev_zzz/progress.json".to_string(),
        ]
    );

    // 空库第三台设备一次拉取：先读到改名批次但因缺前置延后，等创建落地后重试。
    let c_dir = root.path().join("lib_c");
    let c = open_clone_of(&pair.lib_a, &c_dir);
    c.sync_enable().unwrap();
    let pull = c.sync_pull(&pair.remote).unwrap();
    assert_eq!(pull.batches, 2);
    assert_eq!(pull.items_created, 1);
    assert_eq!(pull.items_updated, 1);
    assert_eq!(pull.conflicts, 0);
    assert_eq!(c.item(&id).unwrap().title, "B改名");
    let cursors = c.sync_status().unwrap().cursors;
    assert_eq!(cursors.get("dev_aaa"), Some(&1));
    assert_eq!(cursors.get("dev_zzz"), Some(&1));

    // 反例：远端只有改名批次、缺少创建前置时，不得跳过并推进游标。
    let remote2_dir = root.path().join("remote2");
    let remote2 = LocalDirStorage::new(&remote2_dir);
    for rel in [
        "library.json",
        "devices/dev_aaa/progress.json",
        "batches/dev_aaa/1.json",
    ] {
        let target = remote2_dir.join(rel);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(pair.remote_dir.join(rel), target).unwrap();
    }
    let c2_dir = root.path().join("lib_c2");
    let c2 = open_clone_of(&pair.lib_a, &c2_dir);
    c2.sync_enable().unwrap();
    let err = c2.sync_pull(&remote2).unwrap_err().to_string();
    assert!(err.contains("缺少前置条目"), "{err}");
    let status_before = c2.sync_status().unwrap();
    assert_eq!(status_before.cursors.get("dev_aaa"), None);
    assert_eq!(active_count(&c2), 0);

    for rel in ["devices/dev_zzz/progress.json", "batches/dev_zzz/1.json"] {
        let target = remote2_dir.join(rel);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(pair.remote_dir.join(rel), target).unwrap();
    }
    copy_dir_all(
        &pair.remote_dir.join("attachments"),
        &remote2_dir.join("attachments"),
    );
    let pull2 = c2.sync_pull(&remote2).unwrap();
    assert_eq!(pull2.batches, 2);
    assert_eq!(pull2.items_created, 1);
    assert_eq!(c2.item(&id).unwrap().title, "B改名");
    let cursors2 = c2.sync_status().unwrap().cursors;
    assert_eq!(cursors2.get("dev_aaa"), Some(&1));
    assert_eq!(cursors2.get("dev_zzz"), Some(&1));
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_all(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn title_conflict_preserves_original_titles_with_prefix_and_separator() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = sync_initial(&pair, png_bytes(106));
    let title_a = "【冲突】用户 ／ 原稿一";
    let title_b = "另一 ／ 原稿二";
    pair.a
        .patch(
            &id,
            &Patch {
                title: Some(title_a.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                title: Some(title_b.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();
    pair.a.sync_pull(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();
    let merged_a = pair.a.item(&id).unwrap().title;
    let merged_b = pair.b.item(&id).unwrap().title;
    assert_eq!(merged_a, merged_b);
    assert!(merged_a.contains(title_a), "原稿一必须完整保留：{merged_a}");
    assert!(merged_a.contains(title_b), "原稿二必须完整保留：{merged_a}");
    assert_eq!(active_count(&pair.a), 1);
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64_encode(bytes))
}

#[test]
fn article_markdown_and_images_roundtrip_with_per_attachment_progress() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let inline_png = png_bytes(107);
    let cover_png = png_bytes(108);
    let markdown = "# 正文标题\n\n这是文章正文第一段，用于往返校验。\n\n![正文配图](https://example.test/inline.png)\n\n结尾段落。";
    let html = "<!doctype html><html><head><meta charset=\"utf-8\"><title>示例文章</title></head><body><article><h1>正文标题</h1><p>这是文章正文第一段，用于往返校验。</p><img src=\"https://example.test/inline.png\" alt=\"正文配图\"><p>结尾段落。</p></article></body></html>";
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/post".to_string(),
            title: "示例文章标题".to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文配图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(data_url(&inline_png)),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(data_url(&cover_png)),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: html.to_string(),
            text: "这是文章正文第一段，用于往返校验。".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..Default::default()
        }),
        tags: vec!["article-tag".to_string()],
        note: "文章备注".to_string(),
        ..Default::default()
    };
    let report = pair.a.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_a = pair.a.item(&id).unwrap();
    assert_eq!(item_a.kind, ItemKind::Article);
    assert!(item_a.cover.is_some());
    assert!(!item_a.inline_images.is_empty());

    // 任何对 inflight 整行的 UPDATE 都会被记进审计表（上传每个附件不得重写整批）。
    open_state_db(&pair.lib_a)
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS sync_test_audit(kind TEXT);
             CREATE TRIGGER IF NOT EXISTS sync_test_no_inflight_update
             BEFORE UPDATE ON inflight
             BEGIN INSERT INTO sync_test_audit(kind) VALUES('inflight_update'); END;",
        )
        .unwrap();

    let faulty = FailNthStorage {
        inner: &pair.remote,
        fragment: "attachments/",
        fail_at: 1,
        seen: Cell::new(0),
    };
    assert!(pair.a.sync_push(&faulty).is_err());
    assert_eq!(
        count_rows(&pair.lib_a, "SELECT COUNT(*) FROM inflight_progress"),
        1,
        "上传中断时只应记下已完成的那一个附件进度"
    );
    assert_eq!(count_rows(&pair.lib_a, "SELECT COUNT(*) FROM inflight"), 1);
    assert_eq!(
        count_rows(
            &pair.lib_a,
            "SELECT COUNT(*) FROM sync_test_audit WHERE kind='inflight_update'"
        ),
        0
    );

    let probe = ProbeStorage::new(&pair.remote);
    let resumed = pair.a.sync_push(&probe).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.seq, Some(1));
    assert!(
        resumed.attachments_total >= 3,
        "文章应包含正文/快照/配图等附件"
    );
    assert_eq!(resumed.attachments_uploaded, resumed.attachments_total - 1);
    {
        let puts = probe.puts.borrow();
        let att = puts
            .iter()
            .position(|key| key.starts_with("attachments/"))
            .unwrap();
        let batch = puts
            .iter()
            .position(|key| key.starts_with("batches/"))
            .unwrap();
        let progress = puts
            .iter()
            .position(|key| key.starts_with("devices/"))
            .unwrap();
        assert!(
            att < batch && batch < progress,
            "续传也应先附件后批次再进度：{puts:?}"
        );
    }
    assert_eq!(count_rows(&pair.lib_a, "SELECT COUNT(*) FROM inflight"), 0);
    assert_eq!(
        count_rows(&pair.lib_a, "SELECT COUNT(*) FROM inflight_progress"),
        0
    );
    assert_eq!(
        count_rows(
            &pair.lib_a,
            "SELECT COUNT(*) FROM sync_test_audit WHERE kind='inflight_update'"
        ),
        0,
        "上传过程中发生对 inflight 行的整行 UPDATE"
    );

    let pull_probe = ProbeStorage::new(&pair.remote);
    let pull = pair.b.sync_pull(&pull_probe).unwrap();
    assert_eq!(pull.batches, 1);
    assert_eq!(pull.items_created, 1);
    assert_eq!(*pull_probe.lists.borrow(), vec!["devices/".to_string()]);

    let item_b = pair.b.item(&id).unwrap();
    assert_eq!(item_b.kind, ItemKind::Article);
    assert_eq!(item_b.title, "示例文章标题");
    assert_eq!(item_b.tags, vec!["article-tag".to_string()]);
    assert_eq!(item_b.note, "文章备注");
    assert_eq!(
        item_b.source_url.as_deref(),
        Some("https://example.test/post")
    );
    let cover_rel = item_b.cover.clone().expect("封面应同步");
    assert!(!item_b.inline_images.is_empty());

    let doc_b = pair.b.article(&id).unwrap();
    let md = fs::read_to_string(&doc_b.markdown_path).unwrap();
    assert!(md.contains("这是文章正文第一段，用于往返校验。"));
    assert!(md.contains("结尾段落。"));
    assert!(md.contains("![正文配图]("));
    assert!(!md.contains("https://example.test/inline.png"));
    let html_path = doc_b.html_path.expect("快照 HTML 应同步");
    let snapshot = fs::read_to_string(html_path).unwrap();
    assert!(snapshot.contains("这是文章正文第一段，用于往返校验。"));

    let item_dir_b = doc_b.markdown_path.parent().unwrap().parent().unwrap();
    let inline_rel = &item_b.inline_images[0].path;
    assert!(md.contains(inline_rel.as_str()));
    assert_eq!(
        fs::read(item_dir_b.join(inline_rel)).unwrap(),
        inline_png,
        "文章正文配图字节应完整一致"
    );
    assert_eq!(
        fs::read(item_dir_b.join(cover_rel)).unwrap(),
        cover_png,
        "文章封面字节应完整一致"
    );
}

#[test]
fn resume_reuploads_same_length_corrupted_attachment() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let png = png_bytes(120);
    let id = import_png(&pair.a, "same-len.png", png.clone());
    let faulty = FaultyStorage {
        inner: &pair.remote,
        key_fragment: "batches/",
        fail_after_write: false,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&faulty).is_err());
    let attachment_keys = pair.remote.list("attachments/").unwrap();
    assert_eq!(attachment_keys.len(), 1);
    let attachment_path = pair.remote_dir.join(&attachment_keys[0]);
    let original = fs::read(&attachment_path).unwrap();
    let mut corrupted = original.clone();
    corrupted[0] ^= 0xff;
    assert_eq!(corrupted.len(), original.len());
    fs::write(&attachment_path, &corrupted).unwrap();

    let resumed = pair.a.sync_push(&pair.remote).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.seq, Some(1));
    assert_eq!(
        resumed.attachments_uploaded, 1,
        "同长度损坏附件必须重新上传，不能因已存在而跳过"
    );
    assert_eq!(fs::read(&attachment_path).unwrap(), original);

    let pull = pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(pull.items_created, 1);
    assert_eq!(pair.b.item(&id).unwrap().title, "same-len");
    assert_eq!(fs::read(pair.b.original_path(&id).unwrap()).unwrap(), png);
}

#[test]
fn title_conflict_keeps_user_literal_conflict_json_shape() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = sync_initial(&pair, png_bytes(121));
    let literal = "【冲突】[\"A\",\"B\"]";
    pair.a
        .patch(
            &id,
            &Patch {
                title: Some(literal.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                title: Some("另一标题".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();
    let pull_a = pair.a.sync_pull(&pair.remote).unwrap();
    let pull_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pull_a.conflicts >= 1);
    assert!(pull_b.conflicts >= 1);
    let merged_a = pair.a.item(&id).unwrap().title;
    let merged_b = pair.b.item(&id).unwrap().title;
    assert_eq!(merged_a, merged_b);
    assert!(
        merged_a.contains(literal),
        "用户字面标题不能丢失：{merged_a}"
    );
    assert!(merged_a.contains("另一标题"), "{merged_a}");

    // 第三台设备从线上批次独立合并，也必须得到同一结构化结果。
    let c_dir = root.path().join("lib_c");
    let c = open_clone_of(&pair.lib_a, &c_dir);
    c.sync_enable().unwrap();
    c.sync_pull(&pair.remote).unwrap();
    let merged_c = c.item(&id).unwrap().title;
    assert_eq!(merged_c, merged_a);
    assert!(merged_c.contains(literal), "{merged_c}");
}

#[test]
fn corrupted_sync_state_does_not_block_opening_local_library() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = sync_initial(&pair, png_bytes(122));
    let Pair {
        a,
        b: _b,
        lib_a,
        remote,
        ..
    } = pair;
    drop(a);
    fs::write(state_db_path(&lib_a), b"not a sqlite sync state").unwrap();

    let reopened = Fullfold::open(&lib_a).unwrap();
    assert_eq!(reopened.item(&id).unwrap().title, "sample");
    assert_eq!(active_count(&reopened), 1);
    assert!(reopened.sync_status().is_err());
    assert!(reopened.sync_push(&remote).is_err());
    assert!(reopened.sync_pull(&remote).is_err());
}

#[test]
fn enable_refuses_when_initial_scan_has_failed_items() {
    let root = tempfile::tempdir().unwrap();
    let lib_dir = root.path().join("lib_a");
    let library = Fullfold::open(&lib_dir).unwrap();
    import_png(&library, "ok.png", png_bytes(123));
    drop(library);
    let broken = lib_dir.join("2026").join("2026-12").join("cap_broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("item.json"), b"{not valid json").unwrap();

    let library = Fullfold::open(&lib_dir).unwrap();
    let err = library.sync_enable().unwrap_err().to_string();
    assert!(err.contains("无法读取"), "扫描失败不得静默漏项：{err}");
    assert!(!state_db_path(&lib_dir).exists());
    assert!(!library.sync_status().unwrap().enabled);
}

#[test]
fn repair_inflight_survives_edit_of_the_same_attachment() {
    retry_inflight_after_edit("attachments/", false);
}

#[test]
fn repair_legacy_inflight_recovers_published_batch_after_local_edit() {
    retry_inflight_after_edit("batches/", true);
}

fn retry_inflight_after_edit(failure_key: &'static str, legacy: bool) {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let original = "# 原稿\n\n最初提交的字节。";
    let edited = "# 原稿\n\n中断后改写的字节。";
    let payload = |body: &str| CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/inflight".into(),
            title: "中断时编辑".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: body.into(),
            text: body.into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = pair
        .a
        .save_capture(&payload(original), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let read_body = |library: &Fullfold| {
        fs::read_to_string(library.article(&id).unwrap().markdown_path).unwrap()
    };
    let original_bytes = read_body(&pair.a);
    assert!(original_bytes.contains(original));

    let faulty = FaultyStorage {
        inner: &pair.remote,
        key_fragment: failure_key,
        fail_after_write: legacy,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&faulty).is_err());
    assert!(faulty.failed.get());
    assert_eq!(pair.a.sync_status().unwrap().inflight_seq, Some(1));
    assert_eq!(pair.remote.list("batches/").unwrap().len(), usize::from(legacy));
    let progress_rows = count_rows(&pair.lib_a, "SELECT COUNT(*) FROM inflight_progress");
    if legacy {
        assert!(progress_rows > 0);
        open_state_db(&pair.lib_a).execute("DROP TABLE inflight_attachments", []).unwrap();
    } else {
        assert!(count_rows(&pair.lib_a, "SELECT COUNT(*) FROM inflight_attachments") > 0);
    }
    pair.a
        .apply_article_recapture(
            &id,
            &payload(edited),
            fullfold_core::recapture::RecaptureChoice::Overwrite,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(count_rows(&pair.lib_a, "SELECT COUNT(*) FROM inflight_progress"), progress_rows);
    let edited_bytes = read_body(&pair.a);
    assert_ne!(edited_bytes, original_bytes);
    assert!(edited_bytes.contains(edited));

    let Pair {
        a, b, lib_a, remote, ..
    } = pair;
    drop(a);
    let reopened = Fullfold::open(&lib_a).unwrap();
    let resumed = reopened.sync_push(&remote).unwrap();
    assert!(resumed.resumed && resumed.has_more_pending);
    assert_eq!(resumed.seq, Some(1));
    b.sync_pull(&remote).unwrap();
    assert_eq!(read_body(&b), original_bytes);
    assert_eq!(reopened.sync_push(&remote).unwrap().seq, Some(2));
    b.sync_pull(&remote).unwrap();
    assert_eq!(read_body(&b), edited_bytes);
    assert_eq!(reopened.sync_push(&remote).unwrap(), PushReport::default());
    assert_eq!(count_rows(&lib_a, "SELECT COUNT(*) FROM inflight_attachments"), 0);
    assert_eq!(count_rows(&lib_a, "SELECT COUNT(*) FROM inflight_progress"), 0);
}

#[test]
fn repair_batch_must_read_back_before_progress_advances() {
    struct DropsBatch<'a>(&'a LocalDirStorage);

    impl SyncStorage for DropsBatch<'_> {
        fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
            self.0.get(key)
        }

        fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
            self.0.get_bounded(key, max_bytes)
        }

        fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
            if key.starts_with("batches/") {
                return Ok(());
            }
            self.0.put(key, bytes)
        }

        fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
            self.0.list(prefix)
        }

        fn put_if_version(
            &self,
            key: &str,
            bytes: &[u8],
            expected_version: Option<&str>,
        ) -> fullfold_core::Result<ConditionalPut> {
            self.0.put_if_version(key, bytes, expected_version)
        }
    }

    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    import_png(&pair.a, "pending.png", png_bytes(96));
    assert!(pair.a.sync_push(&DropsBatch(&pair.remote)).is_err());
    assert!(pair.remote.list("devices/").unwrap().is_empty());
    assert_eq!(pair.a.sync_status().unwrap().inflight_seq, Some(1));
    assert_eq!(pair.a.sync_push(&pair.remote).unwrap().seq, Some(1));
    assert_eq!(pair.b.sync_pull(&pair.remote).unwrap().items_created, 1);
}

fn has_saved_gallery_tag(library: &Fullfold, name: &str) -> bool {
    library
        .tags_for(Some(ScopeFilter::Gallery))
        .unwrap()
        .iter()
        .any(|tag| tag.name == name)
}

#[test]
fn repair_published_local_tag_addition_does_not_undo_later_remote_deletion() {
    replay_published_tag_change(true);
}

#[test]
fn repair_published_local_tag_deletion_does_not_undo_later_remote_recreation() {
    replay_published_tag_change(false);
}

fn replay_published_tag_change(add: bool) {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let shared = "shared";
    if add {
        pair.a.create_tag(shared, ScopeFilter::Gallery).unwrap();
    } else {
        pair.a.create_tag(shared, ScopeFilter::Gallery).unwrap();
        pair.a.sync_push(&pair.remote).unwrap();
        pair.b.sync_pull(&pair.remote).unwrap();
        pair.a.delete_tag(shared, ScopeFilter::Gallery).unwrap();
    }

    // 远端进度已经发布，模拟确认回执丢失，原批次尚未完成本机归档。
    let fault = FaultyStorage {
        inner: &pair.remote,
        key_fragment: "progress.json",
        fail_after_write: true,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&fault).is_err());
    assert!(fault.failed.get());
    let seq = pair.a.sync_status().unwrap().inflight_seq.unwrap();
    assert_eq!(pair.b.sync_pull(&pair.remote).unwrap().batches, 1);
    assert_eq!(has_saved_gallery_tag(&pair.b, shared), add);
    if add {
        pair.b.delete_tag(shared, ScopeFilter::Gallery).unwrap();
    } else {
        pair.b.create_tag(shared, ScopeFilter::Gallery).unwrap();
    }
    pair.b.sync_push(&pair.remote).unwrap();
    let batch_count = pair.remote.list("batches/").unwrap().len();

    let Pair {
        a, b, lib_a, remote, ..
    } = pair;
    drop(a);
    let a = Fullfold::open(&lib_a).unwrap();
    assert_eq!(a.sync_status().unwrap().inflight_seq, Some(seq));
    if !add {
        // 已发布旧批次之外的真编辑必须仍待发。
        a.create_tag("after-restart", ScopeFilter::Gallery).unwrap();
    }
    let recovery = ProbeStorage::new(&remote);
    assert_eq!(a.sync_pull(&recovery).unwrap().batches, 1);
    assert_eq!(a.sync_status().unwrap().inflight_seq, None);
    assert_eq!(has_saved_gallery_tag(&a, shared), !add);
    assert_eq!(has_saved_gallery_tag(&a, "after-restart"), !add);
    assert!(recovery.puts.borrow().is_empty(), "拉取确认不得回写旧批次");
    for _ in 0..3 {
        a.sync_pull(&remote).unwrap();
        a.sync_push(&remote).unwrap();
        b.sync_pull(&remote).unwrap();
        b.sync_push(&remote).unwrap();
        for device in [&a, &b] {
            assert_eq!(has_saved_gallery_tag(device, shared), !add);
            assert_eq!(has_saved_gallery_tag(device, "after-restart"), !add);
            assert_eq!(device.sync_status().unwrap().pending_changes, 0);
        }
    }
    assert_eq!(
        remote.list("batches/").unwrap().len(),
        batch_count + usize::from(!add)
    );
}

#[test]
fn repair_tag_recovery_keeps_unpublished_batch_without_progress() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    pair.a.create_tag("unpublished", ScopeFilter::Gallery).unwrap();
    let fault = FaultyStorage {
        inner: &pair.remote,
        key_fragment: "progress.json",
        fail_after_write: false,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&fault).is_err());
    assert_eq!(pair.remote.list("batches/").unwrap().len(), 1);
    assert!(pair.remote.list("devices/").unwrap().is_empty());
    pair.b.create_tag("independent", ScopeFilter::Gallery).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();

    assert_eq!(pair.a.sync_pull(&pair.remote).unwrap().batches, 1);
    assert_eq!(pair.a.sync_status().unwrap().inflight_seq, Some(1));
    assert!(has_saved_gallery_tag(&pair.a, "unpublished"));
    assert!(has_saved_gallery_tag(&pair.a, "independent"));
    let resumed = pair.a.sync_push(&pair.remote).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.seq, Some(1));
    assert_eq!(pair.b.sync_pull(&pair.remote).unwrap().batches, 1);
    assert!(has_saved_gallery_tag(&pair.b, "unpublished"));
}

#[test]
fn repair_tag_recovery_rejects_progress_pointing_to_a_different_batch() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    pair.a.create_tag("published", ScopeFilter::Gallery).unwrap();
    let fault = FaultyStorage {
        inner: &pair.remote,
        key_fragment: "progress.json",
        fail_after_write: true,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&fault).is_err());
    pair.b.sync_pull(&pair.remote).unwrap();
    pair.b.delete_tag("published", ScopeFilter::Gallery).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();

    let before = pair.a.sync_status().unwrap();
    let key = format!("batches/{}/1.json", before.device_id.as_deref().unwrap());
    let original = pair.remote.get(&key).unwrap().unwrap();
    let mut mismatched: serde_json::Value = serde_json::from_slice(&original).unwrap();
    mismatched["changes"][0]["config"]["gallery_tags"] = serde_json::json!([]);
    pair.remote.put(&key, &serde_json::to_vec(&mismatched).unwrap()).unwrap();

    assert!(pair.a.sync_pull(&pair.remote).is_err());
    assert_eq!(pair.a.sync_status().unwrap(), before);
    assert!(has_saved_gallery_tag(&pair.a, "published"));
    pair.remote.put(&key, &original).unwrap();
    pair.a.sync_pull(&pair.remote).unwrap();
    assert!(!has_saved_gallery_tag(&pair.a, "published"));
}

#[test]
fn repair_tag_recovery_keeps_mixed_batch_catalog_resume_after_reopen() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    pair.a.create_tag("mixed", ScopeFilter::Gallery).unwrap();
    let item = import_png(&pair.a, "mixed.png", png_bytes(97));
    let fault = FaultyStorage {
        inner: &pair.remote,
        key_fragment: "progress.json",
        fail_after_write: true,
        failed: Cell::new(false),
    };
    assert!(pair.a.sync_push(&fault).is_err());
    assert_eq!(pair.b.sync_pull(&pair.remote).unwrap().items_created, 1);
    pair.b.delete_tag("mixed", ScopeFilter::Gallery).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();
    assert!(pair.remote.get("catalog/manifest.json").unwrap().is_none());

    pair.a.sync_pull(&pair.remote).unwrap();
    assert!(!has_saved_gallery_tag(&pair.a, "mixed"));
    assert_eq!(pair.a.sync_status().unwrap().inflight_seq, Some(1));
    assert!(pair.remote.get("catalog/manifest.json").unwrap().is_none());
    let Pair {
        a, b, lib_a, remote, ..
    } = pair;
    drop(a);
    let a = Fullfold::open(&lib_a).unwrap();
    assert_eq!(a.sync_pull(&remote).unwrap().batches, 0);
    let resumed = a.sync_push(&remote).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.seq, Some(1));
    assert!(!resumed.has_more_pending);
    assert!(remote.get("catalog/manifest.json").unwrap().is_some());
    assert!(b.item(&item).is_ok());
    assert!(!has_saved_gallery_tag(&a, "mixed"));
    assert!(!has_saved_gallery_tag(&b, "mixed"));
    assert_eq!(a.sync_push(&remote).unwrap(), PushReport::default());
    assert_eq!(b.sync_pull(&remote).unwrap().batches, 0);
    assert_eq!(remote.list("batches/").unwrap().len(), 2);
}
