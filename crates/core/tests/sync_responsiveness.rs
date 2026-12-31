//! T5 同步响应性回归：网络等待期间不持图库写锁，且传输期间的本地修改不丢失。
//!
//! 全部在隔离临时目录内执行；远端使用本机临时目录模拟，不触真实用户配置/图库/网络。

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fullfold_core::config::Edition;
use fullfold_core::config::paths::config_dir_for;
use fullfold_core::recapture::RecaptureChoice;
use fullfold_core::sync::{
    BoundedObject, CatalogReader, ConditionalPut, LocalDirStorage, SyncStorage, VersionedBytes,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter,
    Fullfold, ImportSource, Patch, Sort,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(12, 12);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 5),
            seed.wrapping_add(y as u8 * 9),
            150,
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

fn article_payload(markdown: &str, seed: u8, title: &str) -> CapturePayload {
    let inline_png = png_bytes(seed);
    let cover_png = png_bytes(seed.wrapping_add(1));
    let html = format!("<!doctype html><html><body><p>{markdown}</p></body></html>");
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/responsiveness".to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文图".to_string(),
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
            html,
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..Default::default()
        }),
        tags: vec!["responsiveness".to_string()],
        note: "note".to_string(),
        ..Default::default()
    }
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
    report.imported_ids[0].clone()
}

struct PauseGate {
    method: &'static str,
    key_fragment: String,
    consumed: AtomicBool,
    entered: Mutex<bool>,
    released: Mutex<bool>,
    entered_cv: Condvar,
    released_cv: Condvar,
}

impl PauseGate {
    fn new(method: &'static str, key_fragment: &str) -> Self {
        Self {
            method,
            key_fragment: key_fragment.to_string(),
            consumed: AtomicBool::new(false),
            entered: Mutex::new(false),
            released: Mutex::new(false),
            entered_cv: Condvar::new(),
            released_cv: Condvar::new(),
        }
    }

    fn pause(&self, method: &str, key: &str) {
        if method != self.method || !key.contains(&self.key_fragment) {
            return;
        }
        if self.consumed.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.entered.lock().unwrap() = true;
        self.entered_cv.notify_all();
        let mut released = self.released.lock().unwrap();
        while !*released {
            released = self.released_cv.wait(released).unwrap();
        }
    }

    fn wait_until_paused(&self, timeout: Duration) -> bool {
        let guard = self.entered.lock().unwrap();
        let deadline = Instant::now() + timeout;
        let mut guard = guard;
        loop {
            if *guard {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, _) = self.entered_cv.wait_timeout(guard, remaining).unwrap();
            guard = next;
        }
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.released_cv.notify_all();
    }
}

struct GatedStorage<'a> {
    inner: &'a LocalDirStorage,
    gate: &'a PauseGate,
}

impl SyncStorage for GatedStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.gate.pause("get", key);
        self.inner.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.gate.pause("get", key);
        self.inner.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.gate.pause("put", key);
        self.inner.put(key, bytes)
    }

    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.gate.pause("list", prefix);
        self.inner.list(prefix)
    }

    fn get_with_version(
        &self,
        key: &str,
    ) -> fullfold_core::Result<Option<VersionedBytes>> {
        self.gate.pause("get_with_version", key);
        self.inner.get_with_version(key)
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        self.gate.pause("put_if_version", key);
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

/// 在远端暂停期间执行本地操作；若在超时内被写锁阻塞则释放远端并明确失败。
fn completes_during_pause<T: Send>(
    label: &str,
    gate: &PauseGate,
    operation: impl FnOnce() -> T + Send,
) -> T {
    let result = Arc::new(Mutex::new(None));
    let done = Arc::new(AtomicBool::new(false));
    thread::scope(|scope| {
        let slot = result.clone();
        let done_flag = done.clone();
        let handle = scope.spawn(move || {
            let value = operation();
            *slot.lock().unwrap() = Some(value);
            done_flag.store(true, Ordering::SeqCst);
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        if !done.load(Ordering::SeqCst) {
            gate.release();
            let _ = handle.join();
            panic!("{label} 在远端等待期间被图库写锁阻塞");
        }
        handle.join().unwrap();
    });
    result.lock().unwrap().take().expect("本地操作应完成")
}

fn wait_entered_or_release(gate: &PauseGate, label: &str) {
    if !gate.wait_until_paused(Duration::from_secs(3)) {
        gate.release();
        panic!("{label} 未进入受控远端等待点");
    }
}

#[test]
fn push_wait_preserves_local_rename_and_new_clip() {
    let root = tempfile::tempdir().unwrap();
    let a = Fullfold::open_with_sync_install_id(root.path().join("lib_a"), "install-resp-push-a")
        .unwrap();
    let b = Fullfold::open_with_sync_install_id(root.path().join("lib_b"), "install-resp-push-b")
        .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = import_png(&a, "first.png", png_bytes(1));
    a.sync_enable().unwrap();
    let gate = PauseGate::new("get", "batches/");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let (push_result, local_result) = thread::scope(|scope| {
        let push_handle = scope.spawn(|| a.sync_push(&gated));
        wait_entered_or_release(&gate, "push");
        let title = completes_during_pause("推送等待期间同条改名", &gate, || {
            a.patch(
                &id,
                &Patch {
                    title: Some("暂停期间本地改名".to_string()),
                    ..Default::default()
                },
            )
            .map(|_| ())
        });
        let new_id = completes_during_pause("推送等待期间新增剪藏", &gate, || {
            import_png(&a, "during-pause.png", png_bytes(2))
        });
        gate.release();
        (push_handle.join().unwrap(), (title, new_id))
    });
    let (title_result, new_id) = local_result;
    title_result.unwrap();
    let pushed = push_result.unwrap();
    assert_eq!(pushed.seq, Some(1));
    assert_eq!(pushed.changes, 1);
    assert!(pushed.has_more_pending, "传输期间的本地修改应保留为待发");
    assert_eq!(a.sync_status().unwrap().pending_changes, 2);

    let second = a.sync_push(&remote).unwrap();
    assert_eq!(second.changes, 2);
    assert!(!second.has_more_pending);

    let joined = b.sync_join(&remote).unwrap();
    assert_eq!(joined.library_id.as_deref(), Some(a.info().id.as_str()));
    b.sync_pull(&remote).unwrap();
    assert_eq!(b.item(&id).unwrap().title, "暂停期间本地改名");
    assert!(b.item(&new_id).is_ok());
    let page = b.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.items.len(), 2);
}

#[test]
fn push_wait_preserves_recapture_and_catalog_never_leaks_draft() {
    let root = tempfile::tempdir().unwrap();
    let a = Fullfold::open_with_sync_install_id(root.path().join("lib_a"), "install-resp-cat-a")
        .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let initial = article_payload("# 初始正文\n\n初始唯一内容", 10, "初始标题");
    let id = a
        .save_capture(&initial, &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    a.sync_enable().unwrap();
    a.sync_push(&remote).unwrap();
    let initial_reader = CatalogReader::new(
        &remote,
        a.info().id.as_str(),
        root.path().join("cache-initial"),
    );
    let initial_slice = initial_reader.open_recent().unwrap();
    let initial_entry = initial_slice
        .items
        .iter()
        .find(|item| item.entry.id == id)
        .expect("初始条目应已发布到目录");
    assert_eq!(initial_entry.entry.title, "初始标题");

    // 已提交批次：新标题 + 重抓正文与配图。
    let committed = article_payload("# 已提交正文\n\n批次正文唯一内容", 11, "初始标题");
    a.apply_article_recapture(&id, &committed, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    a.patch(
        &id,
        &Patch {
            title: Some("已提交标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    let gate = PauseGate::new("get", "batches/");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let push_result = thread::scope(|scope| {
        let handle = scope.spawn(|| a.sync_push(&gated));
        wait_entered_or_release(&gate, "push-recapture");
        completes_during_pause("推送等待期间重抓文章", &gate, || {
            let draft = article_payload("# 暂停草稿正文\n\n未提交正文唯一内容", 12, "初始标题");
            a.apply_article_recapture(&id, &draft, RecaptureChoice::Overwrite, &mut |_| {})
                .unwrap();
            a.patch(
                &id,
                &Patch {
                    title: Some("暂停未提交标题".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        });
        gate.release();
        handle.join().unwrap()
    });
    let pushed = push_result.unwrap();
    assert_eq!(pushed.changes, 1);
    assert!(pushed.has_more_pending);

    // 目录发布不得泄露传输期间的未提交草稿（保持已提交旧目录值）。
    let after_first = CatalogReader::new(
        &remote,
        a.info().id.as_str(),
        root.path().join("cache-after-first"),
    );
    let slice = after_first.open_recent().unwrap();
    let entry = slice
        .items
        .iter()
        .find(|item| item.entry.id == id)
        .expect("旧目录条目仍在");
    assert_ne!(entry.entry.title, "暂停未提交标题");
    assert_eq!(entry.entry.title, "初始标题");
    let body = after_first.read_body(&entry.entry).unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(!body.contains("未提交正文唯一内容"), "{body}");
    assert!(body.contains("初始唯一内容"), "{body}");

    // 后续推送把暂停期间的正文/配图/标题全部同步，再更新目录。
    let second = a.sync_push(&remote).unwrap();
    assert_eq!(second.changes, 1);
    assert!(second.attachments_uploaded >= 1, "{second:?}");
    assert!(!second.has_more_pending);
    assert_eq!(a.item(&id).unwrap().title, "暂停未提交标题");
    let after_second = CatalogReader::new(
        &remote,
        a.info().id.as_str(),
        root.path().join("cache-after-second"),
    );
    let slice = after_second.open_recent().unwrap();
    let entry = slice
        .items
        .iter()
        .find(|item| item.entry.id == id)
        .expect("同步后条目应更新");
    assert_eq!(entry.entry.title, "暂停未提交标题");
    let body = after_second.read_body(&entry.entry).unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("未提交正文唯一内容"), "{body}");
}

#[test]
fn pull_wait_preserves_local_draft_and_new_clip() {
    let root = tempfile::tempdir().unwrap();
    let a = Fullfold::open_with_sync_install_id(root.path().join("lib_a"), "install-resp-pull-a")
        .unwrap();
    let b = Fullfold::open_with_sync_install_id(root.path().join("lib_b"), "install-resp-pull-b")
        .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = import_png(&a, "shared.png", png_bytes(20));
    a.sync_enable().unwrap();
    a.sync_push(&remote).unwrap();
    b.sync_join(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    assert!(b.item(&id).is_ok());

    a.patch(
        &id,
        &Patch {
            title: Some("远端并发改名".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    a.sync_push(&remote).unwrap();

    let gate = PauseGate::new("get", "batches/");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let (pull_result, local_id) = thread::scope(|scope| {
        let pull_handle = scope.spawn(|| b.sync_pull(&gated));
        wait_entered_or_release(&gate, "pull");
        completes_during_pause("拉取等待期间本地改稿", &gate, || {
            b.patch(
                &id,
                &Patch {
                    title: Some("本地暂停改稿".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        });
        let new_id = completes_during_pause("拉取等待期间新增本地剪藏", &gate, || {
            import_png(&b, "local-during-pull.png", png_bytes(21))
        });
        gate.release();
        (pull_handle.join().unwrap(), new_id)
    });
    let pulled = pull_result.unwrap();
    assert!(pulled.batches >= 1, "{pulled:?}");
    let merged_title = b.item(&id).unwrap().title;
    assert!(
        merged_title.contains("远端并发改名") && merged_title.contains("本地暂停改稿"),
        "拉取期间本地改稿与远端改稿都必须保留：{merged_title}"
    );
    assert!(b.item(&local_id).is_ok());
    assert!(b.sync_status().unwrap().pending_changes >= 2);

    b.sync_push(&remote).unwrap();
    a.sync_pull(&remote).unwrap();
    assert_eq!(a.item(&id).unwrap().title, merged_title);
    assert!(a.item(&local_id).is_ok());
}

#[test]
fn same_library_concurrent_sync_is_serialized() {
    let root = tempfile::tempdir().unwrap();
    let a = Fullfold::open_with_sync_install_id(root.path().join("lib_a"), "install-resp-serial")
        .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    import_png(&a, "serial.png", png_bytes(30));
    a.sync_enable().unwrap();
    let gate = PauseGate::new("get", "batches/");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let second_done = Arc::new(AtomicBool::new(false));
    let second_done_flag = second_done.clone();
    thread::scope(|scope| {
        let first = scope.spawn(|| a.sync_push(&gated));
        wait_entered_or_release(&gate, "serial push");
        let second = scope.spawn(|| {
            let result = a.sync_pull(&remote);
            second_done_flag.store(true, Ordering::SeqCst);
            result
        });
        thread::sleep(Duration::from_millis(120));
        assert!(
            !second_done.load(Ordering::SeqCst),
            "同库第二次同步必须等待进行中的同步结束"
        );
        gate.release();
        assert!(first.join().unwrap().is_ok());
        assert!(second.join().unwrap().is_ok());
        assert!(second_done.load(Ordering::SeqCst));
    });
}

#[test]
fn push_catalog_wait_does_not_block_local_edit_or_leak_draft() {
    let root = tempfile::tempdir().unwrap();
    let a = Fullfold::open_with_sync_install_id(root.path().join("lib_a"), "install-resp-catalog")
        .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = import_png(&a, "catalog.png", png_bytes(40));
    a.sync_enable().unwrap();
    a.sync_push(&remote).unwrap();

    a.patch(
        &id,
        &Patch {
            title: Some("批次已提交标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let gate = PauseGate::new("get_with_version", "catalog/manifest.json");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let push_result = thread::scope(|scope| {
        let handle = scope.spawn(|| a.sync_push(&gated));
        wait_entered_or_release(&gate, "catalog publish");
        completes_during_pause("目录发布等待期间本地改名", &gate, || {
            a.patch(
                &id,
                &Patch {
                    title: Some("目录发布期间草稿".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        });
        gate.release();
        handle.join().unwrap()
    });
    let pushed = push_result.unwrap();
    assert!(pushed.has_more_pending);
    let reader = CatalogReader::new(
        &remote,
        a.info().id.as_str(),
        root.path().join("cache-1"),
    );
    let slice = reader.open_recent().unwrap();
    let entry = slice
        .items
        .iter()
        .find(|item| item.entry.id == id)
        .expect("条目应在目录");
    assert_eq!(entry.entry.title, "批次已提交标题");
    assert_ne!(entry.entry.title, "目录发布期间草稿");

    assert_eq!(a.sync_push(&remote).unwrap().changes, 1);
    let reader = CatalogReader::new(
        &remote,
        a.info().id.as_str(),
        root.path().join("cache-2"),
    );
    let slice = reader.open_recent().unwrap();
    let entry = slice
        .items
        .iter()
        .find(|item| item.entry.id == id)
        .expect("条目应在目录");
    assert_eq!(entry.entry.title, "目录发布期间草稿");
}


#[test]
fn same_install_multi_empty_library_first_enable_is_atomic() {
    const CHILD_ROOT: &str = "FULLFOLD_SYNC_RESPONSIVENESS_CHILD_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        run_multi_library_enable_child(PathBuf::from(root));
        return;
    }
    let sandbox = tempfile::tempdir().unwrap();
    for name in [
        "home",
        "xdg-config",
        "xdg-cache",
        "xdg-data",
        "appdata",
        "localappdata",
        "tmp",
    ] {
        fs::create_dir_all(sandbox.path().join(name)).unwrap();
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "same_install_multi_empty_library_first_enable_is_atomic",
        ])
        .env(CHILD_ROOT, sandbox.path())
        .env("HOME", sandbox.path().join("home"))
        .env("USERPROFILE", sandbox.path().join("home"))
        .env("XDG_CONFIG_HOME", sandbox.path().join("xdg-config"))
        .env("XDG_CACHE_HOME", sandbox.path().join("xdg-cache"))
        .env("XDG_DATA_HOME", sandbox.path().join("xdg-data"))
        .env("APPDATA", sandbox.path().join("appdata"))
        .env("LOCALAPPDATA", sandbox.path().join("localappdata"))
        .env("TMPDIR", sandbox.path().join("tmp"))
        .env_remove("FULLFOLD_DEV_EDITION")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "隔离并发子进程失败：status={:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_multi_library_enable_child(sandbox: PathBuf) {
    let config_dir = config_dir_for(Edition::Release).expect("隔离环境应能解析配置目录");
    assert!(
        config_dir.starts_with(&sandbox),
        "配置目录必须在隔离沙箱内：{}",
        config_dir.display()
    );
    let install_path = config_dir.join("sync-install-id");
    let workers = 12usize;
    let mut libraries = Vec::new();
    for index in 0..workers {
        let lib_path = sandbox.join(format!("library-{index}"));
        let library = Fullfold::open(&lib_path).unwrap();
        libraries.push((lib_path, library));
    }
    let barrier = Arc::new(Barrier::new(workers));
    let results: Vec<_> = thread::scope(|scope| {
        let mut handles = Vec::new();
        for (lib_path, library) in &libraries {
            let barrier = barrier.clone();
            let lib_path = lib_path.clone();
            handles.push(scope.spawn(move || {
                barrier.wait();
                (lib_path, library.sync_enable())
            }));
        }
        handles.into_iter().map(|handle| handle.join().unwrap()).collect()
    });
    let mut bindings = Vec::new();
    for (lib_path, result) in results {
        result.unwrap_or_else(|error| {
            panic!(
                "同安装多空库并发首次启用失败（{}）：{error}",
                lib_path.display()
            )
        });
        let db = rusqlite::Connection::open(lib_path.join(".fullfold/sync/state.db")).unwrap();
        let binding: String = db
            .query_row(
                "SELECT value FROM meta WHERE key = 'install_binding'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        bindings.push(binding);
    }
    assert!(
        bindings.iter().all(|binding| binding == &bindings[0]),
        "同安装多空库应绑定同一完整安装标识：{bindings:?}"
    );
    let raw = fs::read_to_string(&install_path).expect("安装标识文件应存在");
    let id = raw.trim();
    assert!(
        raw == format!("{id}\n"),
        "安装标识必须是完整单值文件，不能为空或半截：{raw:?}"
    );
    assert!(id.starts_with("inst_"), "{id}");
    assert!(
        id.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')),
        "{id}"
    );
}

#[test]
fn join_network_wait_allows_new_local_item_and_rejects_join() {
    let root = tempfile::tempdir().unwrap();
    let source = Fullfold::open_with_sync_install_id(
        root.path().join("source"),
        "install-resp-join-source",
    )
    .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    import_png(&source, "seed.png", png_bytes(50));
    source.sync_enable().unwrap();
    source.sync_push(&remote).unwrap();

    let target_dir = root.path().join("target");
    let target = Fullfold::open_with_sync_install_id(
        &target_dir,
        "install-resp-join-target",
    )
    .unwrap();
    let original_id = target.info().id.clone();
    let gate = PauseGate::new("get", "library.json");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let (join_result, local_id) = thread::scope(|scope| {
        let handle = scope.spawn(|| target.sync_join(&gated));
        wait_entered_or_release(&gate, "加入读取远端库头");
        let local_id = completes_during_pause("加入等待期间新增本地条目", &gate, || {
            import_png(&target, "join-during-wait.png", png_bytes(51))
        });
        gate.release();
        (handle.join().unwrap(), local_id)
    });
    let err = join_result.unwrap_err().to_string();
    assert!(err.contains("空图库"), "{err}");
    assert_eq!(target.info().id, original_id, "拒绝加入不得改写图库 ID");
    assert!(target.item(&local_id).is_ok(), "等待期间新增条目必须保留");
    assert!(!target.sync_status().unwrap().enabled);
    assert!(!target_dir.join(".fullfold/sync/state.db").exists());
}

#[test]
fn join_install_identity_failure_does_not_mutate_library_id() {
    let root = tempfile::tempdir().unwrap();
    let source = Fullfold::open_with_sync_install_id(
        root.path().join("source"),
        "install-resp-join-bad-id-source",
    )
    .unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    import_png(&source, "seed.png", png_bytes(52));
    source.sync_enable().unwrap();
    source.sync_push(&remote).unwrap();

    let target_dir = root.path().join("target");
    let target = Fullfold::open_with_sync_install_id(
        &target_dir,
        "bad id with space",
    )
    .unwrap();
    let original_id = target.info().id.clone();
    let err = target.sync_join(&remote).unwrap_err().to_string();
    assert!(err.contains("非法"), "{err}");
    assert_eq!(target.info().id, original_id, "安装标识失败不得先改写库 ID");
    assert!(!target.sync_status().unwrap().enabled);
    assert!(!target_dir.join(".fullfold/sync/state.db").exists());
}

#[test]
fn same_library_distinct_instances_serialize_via_os_file_lock() {
    let root = tempfile::tempdir().unwrap();
    let lib_dir = root.path().join("lib_a");
    let first_instance =
        Fullfold::open_with_sync_install_id(&lib_dir, "install-resp-filelock").unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    import_png(&first_instance, "filelock.png", png_bytes(53));
    first_instance.sync_enable().unwrap();
    let second_instance =
        Fullfold::open_with_sync_install_id(&lib_dir, "install-resp-filelock").unwrap();

    let gate = PauseGate::new("get", "batches/");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let second_done = Arc::new(AtomicBool::new(false));
    let second_done_flag = second_done.clone();
    thread::scope(|scope| {
        let first = scope.spawn(|| first_instance.sync_push(&gated));
        wait_entered_or_release(&gate, "跨句柄同库推送");
        let second = scope.spawn(|| {
            let result = second_instance.sync_pull(&remote);
            second_done_flag.store(true, Ordering::SeqCst);
            result
        });
        thread::sleep(Duration::from_millis(120));
        assert!(
            !second_done.load(Ordering::SeqCst),
            "同一图库不同句柄也必须由 OS 文件锁串行"
        );
        gate.release();
        assert!(first.join().unwrap().is_ok());
        assert!(second.join().unwrap().is_ok());
        assert!(second_done.load(Ordering::SeqCst));
    });
}

#[test]
fn different_libraries_sync_locks_are_independent() {
    let root = tempfile::tempdir().unwrap();
    let a = Fullfold::open_with_sync_install_id(
        root.path().join("lib_a"),
        "install-resp-diff-a",
    )
    .unwrap();
    let b = Fullfold::open_with_sync_install_id(
        root.path().join("lib_b"),
        "install-resp-diff-b",
    )
    .unwrap();
    let remote_a = LocalDirStorage::new(root.path().join("remote_a"));
    let remote_b = LocalDirStorage::new(root.path().join("remote_b"));
    import_png(&a, "a.png", png_bytes(54));
    import_png(&b, "b.png", png_bytes(55));
    a.sync_enable().unwrap();
    b.sync_enable().unwrap();

    let gate = PauseGate::new("get", "batches/");
    let gated_a = GatedStorage {
        inner: &remote_a,
        gate: &gate,
    };
    let (a_result, b_result) = thread::scope(|scope| {
        let a_handle = scope.spawn(|| a.sync_push(&gated_a));
        wait_entered_or_release(&gate, "图库 A 推送等待");
        let b_result = completes_during_pause("图库 A 等待期间图库 B 推送", &gate, || {
            b.sync_push(&remote_b)
        });
        gate.release();
        (a_handle.join().unwrap(), b_result)
    });
    assert_eq!(a_result.unwrap().changes, 1);
    assert_eq!(b_result.unwrap().changes, 1);
}

#[test]
fn read_only_sync_checks_do_not_create_lock_file() {
    let root = tempfile::tempdir().unwrap();
    let lib_dir = root.path().join("lib_ro");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library =
        Fullfold::open_with_sync_install_id(&lib_dir, "install-resp-readonly").unwrap();
    import_png(&library, "ro.png", png_bytes(56));
    library.sync_enable().unwrap();
    let lock_path = lib_dir.join(".fullfold/sync/sync.lock");
    assert!(!lock_path.exists(), "仅启用不得创建锁文件");
    drop(library);

    let read_only = Fullfold::open_read_only(&lib_dir).unwrap();
    assert!(read_only.sync_push(&remote).is_err());
    assert!(read_only.sync_pull(&remote).is_err());
    assert!(read_only.sync_rebuild_catalog(&remote).is_err());
    assert!(
        !lock_path.exists(),
        "只读图库的同步检查必须拒绝且不创建锁文件"
    );
    assert!(!remote.list("").unwrap().iter().any(|key| key == "library.json"));
}

struct MarkerStorage {
    inner: LocalDirStorage,
    marker: PathBuf,
}

impl MarkerStorage {
    fn touch(&self) {
        let _ = fs::write(&self.marker, b"touched");
    }
}

impl SyncStorage for MarkerStorage {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.touch();
        self.inner.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.touch();
        self.inner.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.touch();
        self.inner.put(key, bytes)
    }

    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.touch();
        self.inner.list(prefix)
    }

    fn get_with_version(
        &self,
        key: &str,
    ) -> fullfold_core::Result<Option<VersionedBytes>> {
        self.touch();
        self.inner.get_with_version(key)
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        self.touch();
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

#[test]
fn cross_process_same_library_sync_is_serialized() {
    const CHILD_MODE: &str = "FULLFOLD_SYNC_RESPONSIVENESS_CROSS_MODE";
    const CHILD_LIB: &str = "FULLFOLD_SYNC_RESPONSIVENESS_CROSS_LIB";
    const CHILD_REMOTE: &str = "FULLFOLD_SYNC_RESPONSIVENESS_CROSS_REMOTE";
    const CHILD_STARTED: &str = "FULLFOLD_SYNC_RESPONSIVENESS_CROSS_STARTED";
    const CHILD_TOUCHED: &str = "FULLFOLD_SYNC_RESPONSIVENESS_CROSS_TOUCHED";

    if std::env::var_os(CHILD_MODE).is_some() {
        let lib_dir = PathBuf::from(std::env::var_os(CHILD_LIB).unwrap());
        let remote_dir = PathBuf::from(std::env::var_os(CHILD_REMOTE).unwrap());
        let started = PathBuf::from(std::env::var_os(CHILD_STARTED).unwrap());
        let touched = PathBuf::from(std::env::var_os(CHILD_TOUCHED).unwrap());
        let library =
            Fullfold::open_with_sync_install_id(&lib_dir, "install-resp-cross-proc").unwrap();
        fs::write(&started, b"started").unwrap();
        let storage = MarkerStorage {
            inner: LocalDirStorage::new(remote_dir),
            marker: touched,
        };
        let result = library.sync_pull(&storage);
        if let Err(error) = result {
            panic!("子进程拉取失败：{error}");
        }
        return;
    }

    let root = tempfile::tempdir().unwrap();
    let lib_dir = root.path().join("lib_a");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library =
        Fullfold::open_with_sync_install_id(&lib_dir, "install-resp-cross-proc").unwrap();
    import_png(&library, "cross.png", png_bytes(57));
    library.sync_enable().unwrap();

    let gate = PauseGate::new("get", "batches/");
    let gated = GatedStorage {
        inner: &remote,
        gate: &gate,
    };
    let started = root.path().join("child-started");
    let touched = root.path().join("child-touched");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "cross_process_same_library_sync_is_serialized"])
        .env(CHILD_MODE, "1")
        .env(CHILD_LIB, &lib_dir)
        .env(CHILD_REMOTE, root.path().join("remote"))
        .env(CHILD_STARTED, &started)
        .env(CHILD_TOUCHED, &touched)
        .spawn()
        .unwrap();
    let (push_result, bypassed, exited_early, status) = thread::scope(|scope| {
        let push = scope.spawn(|| library.sync_push(&gated));
        wait_entered_or_release(&gate, "跨进程推送等待");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !started.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let started_ok = started.exists();
        let mut bypassed = false;
        let mut exited_early = None;
        if started_ok {
            let observe = Instant::now() + Duration::from_millis(250);
            while Instant::now() < observe {
                if touched.exists() {
                    bypassed = true;
                    break;
                }
                if let Some(done) = child.try_wait().unwrap() {
                    exited_early = Some(done);
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        gate.release();
        let push_result = push.join().unwrap();
        let status = if let Some(status) = exited_early {
            status
        } else {
            child.wait().unwrap()
        };
        (push_result, !started_ok || bypassed, exited_early.is_some(), status)
    });
    assert!(push_result.is_ok(), "父进程推送失败：{push_result:?}");
    assert!(!bypassed, "子进程不得在父进程持锁期间访问远端或绕过文件锁");
    assert!(!exited_early, "子进程不得在父进程释放前完成同步");
    assert!(status.success(), "子进程拉取应成功退出");
    assert!(touched.exists(), "释放后子进程应实际执行拉取");
}
