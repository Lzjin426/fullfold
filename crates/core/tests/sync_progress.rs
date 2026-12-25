//! 首次上传真实进度 / 暂停续传 / 进度持久化 / 有界并发与内存上限 / 超限隔离 回归。
//!
//! 全部使用临时图库、临时配置目录与内存 `MemoryRemote`，不触网。

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fullfold_core::sync::*;
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold,
};

const NOW: i64 = 1_800_000_000_000;

fn capture_article(backend: &Fullfold, title: &str, markdown: &str) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{title}"),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            excerpt: Some("摘要".to_string()),
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<html><body><h1>{title}</h1><p>正文</p></body></html>"),
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("捕获文章");
    assert!(report.failed.is_empty());
    report.items[0].clone()
}

fn find_item_dirs(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".fullfold" || name == ".tuxia" || name == "cache" || name == "staging" {
            continue;
        }
        if path.join("item.json").is_file() {
            out.push(path.clone());
        }
        find_item_dirs(&path, out);
    }
}

fn item_dir(root: &Path, id: &str) -> PathBuf {
    let mut dirs = Vec::new();
    find_item_dirs(root, &mut dirs);
    for dir in dirs {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join("item.json")).unwrap()) {
            if value.get("id").and_then(|v| v.as_str()) == Some(id) {
                return dir;
            }
        }
    }
    panic!("找不到条目目录 {id}");
}

fn write_item_asset(root: &Path, id: &str, rel: &str, bytes: &[u8]) -> String {
    let dir = item_dir(root, id);
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, bytes).unwrap();
    let item_rel = dir
        .strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    format!("{item_rel}/{rel}")
}

fn write_sparse(root: &Path, id: &str, rel: &str, size: u64) -> (String, PathBuf) {
    let dir = item_dir(root, id);
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let file = File::create(&path).unwrap();
    file.set_len(size).unwrap();
    let item_rel = dir
        .strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    (format!("{item_rel}/{rel}"), path)
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    config: PathBuf,
    library_id: String,
}

impl Fixture {
    fn new(articles: usize) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let config = tmp.path().join("config");
        let backend = Fullfold::open(&root).unwrap();
        for i in 0..articles {
            capture_article(
                &backend,
                &format!("文章{i}"),
                &format!("标题{i}\n\n正文段落 {i} 内容。\n"),
            );
        }
        let library_id = backend.info().id;
        Self {
            _tmp: tmp,
            root,
            config,
            library_id,
        }
    }

    fn engine(&self) -> SyncEngine {
        let engine = SyncEngine::open(&self.root, &self.config, "测试设备").unwrap();
        if !engine.paths().state_path().is_file() {
            engine.start_sync_scope(SyncScope::default()).unwrap();
        }
        engine
    }

    fn paths(&self) -> SyncPaths {
        SyncPaths::for_library(&self.config, &self.library_id)
    }
}

#[derive(Default)]
struct TestControl {
    pause: Arc<AtomicBool>,
    events: Mutex<Vec<SyncProgress>>,
    concurrency: Option<usize>,
    max_buffer: Option<u64>,
    pause_after_upload_done: Option<usize>,
    pause_armed: AtomicBool,
}

impl TestControl {
    fn new() -> Self {
        Self::default()
    }

    fn events(&self) -> Vec<SyncProgress> {
        self.events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

impl SyncControl for TestControl {
    fn is_paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    fn on_progress(&self, progress: &SyncProgress) {
        self.events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(progress.clone());
        if let Some(threshold) = self.pause_after_upload_done {
            if progress.phase == SyncPhase::Uploading
                && progress.objects_done >= threshold
                && !self.pause_armed.swap(true, Ordering::SeqCst)
            {
                self.pause.store(true, Ordering::SeqCst);
            }
        }
    }

    fn upload_concurrency(&self) -> usize {
        self.concurrency
            .unwrap_or(DEFAULT_UPLOAD_CONCURRENCY)
    }

    fn max_upload_buffer_bytes(&self) -> u64 {
        self.max_buffer.unwrap_or(MAX_UPLOAD_BUFFER_BYTES)
    }
}

#[derive(Default)]
struct ProbeStats {
    active_large: AtomicUsize,
    peak_large: AtomicUsize,
    active_large_bytes: AtomicUsize,
    peak_large_bytes: AtomicUsize,
    put_calls: AtomicUsize,
}

/// 测试远端：转发到 `MemoryRemote`，可注入第 N 次 put 失败/延迟并统计大对象并发。
struct ProbeRemote {
    inner: Arc<MemoryRemote>,
    delay_ms: u64,
    fail_put_at: Option<usize>,
    fail_error: Option<RemoteError>,
    pause_flag: Option<Arc<AtomicBool>>,
    stats: ProbeStats,
}

impl ProbeRemote {
    fn new(inner: Arc<MemoryRemote>) -> Self {
        Self {
            inner,
            delay_ms: 0,
            fail_put_at: None,
            fail_error: None,
            pause_flag: None,
            stats: ProbeStats::default(),
        }
    }
}

const LARGE_PROBE_BYTES: usize = 100 * 1024;

impl SyncRemote for ProbeRemote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        self.inner.test_connection()
    }
    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        self.inner.get_head()
    }
    fn put_head(
        &self,
        expected: Option<&HeadRef>,
        new: &Head,
    ) -> Result<HeadRef, RemoteError> {
        self.inner.put_head(expected, new)
    }
    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError> {
        self.inner.object_exists(key)
    }
    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        self.inner.get_object(key)
    }
    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError> {
        let call = self.stats.put_calls.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_put_at == Some(call) {
            if let Some(pause) = &self.pause_flag {
                // 模拟并发按下暂停与远端限流错误同时发生。
                pause.store(true, Ordering::SeqCst);
            }
            return Err(self
                .fail_error
                .clone()
                .unwrap_or_else(|| RemoteError::new(RemoteErrorKind::Server { status: 503 })));
        }
        let large = bytes.len() >= LARGE_PROBE_BYTES;
        if large {
            let active = self.stats.active_large.fetch_add(1, Ordering::SeqCst) + 1;
            self.stats.peak_large.fetch_max(active, Ordering::SeqCst);
            let active_bytes = self
                .stats
                .active_large_bytes
                .fetch_add(bytes.len(), Ordering::SeqCst)
                + bytes.len();
            self.stats
                .peak_large_bytes
                .fetch_max(active_bytes, Ordering::SeqCst);
        }
        if self.delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(self.delay_ms));
        }
        let result = self.inner.put_object(key, bytes);
        if large {
            self.stats.active_large.fetch_sub(1, Ordering::SeqCst);
            self.stats
                .active_large_bytes
                .fetch_sub(bytes.len(), Ordering::SeqCst);
        }
        result
    }
    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError> {
        self.inner.delete_object(key)
    }
}

fn remote_wrapper(remote: &Arc<MemoryRemote>) -> ProbeRemote {
    ProbeRemote {
        inner: remote.clone(),
        delay_ms: 0,
        fail_put_at: None,
        fail_error: None,
        pause_flag: None,
        stats: ProbeStats::default(),
    }
}

#[test]
fn scan_progress_is_monotonic_with_unknown_total_and_upload_reports_real_counts() {
    let fx = Fixture::new(3);
    let first_id = fx
        .engine()
        .load_state()
        .map(|_| ())
        .and_then(|_| {
            let mut dirs = Vec::new();
            find_item_dirs(&fx.root, &mut dirs);
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(dirs[0].join("item.json")).unwrap()).unwrap();
            Ok(value["id"].as_str().unwrap().to_string())
        })
        .unwrap();
    let small = write_item_asset(&fx.root, &first_id, "files/note.bin", &vec![7u8; 4096]);
    let large = write_item_asset(&fx.root, &first_id, "files/pic.bin", &vec![9u8; 8192]);

    let remote = Arc::new(MemoryRemote::new());
    let probe = remote_wrapper(&remote);
    let control = TestControl::new();
    let outcome = fx
        .engine()
        .sync_once_with(&probe, NOW, &control)
        .expect("首次同步成功");
    assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert!(!outcome.summary.contains("超过 1 GiB"));

    let events = control.events();
    let scanning: Vec<&SyncProgress> = events
        .iter()
        .filter(|p| p.phase == SyncPhase::Scanning)
        .collect();
    assert!(scanning.len() >= 3, "应逐步回报扫描进度：{}", scanning.len());
    assert!(scanning.iter().all(|p| p.items_total.is_none() && p.files_total.is_none()));
    assert!(
        scanning
            .windows(2)
            .all(|w| w[0].items_scanned <= w[1].items_scanned
                && w[0].files_scanned <= w[1].files_scanned
                && w[0].bytes_scanned <= w[1].bytes_scanned),
        "扫描进度必须单调不减"
    );
    let last_scan = scanning.last().unwrap();
    assert_eq!(last_scan.items_scanned, 3);
    assert!(last_scan.files_scanned >= 2);
    assert!(last_scan.bytes_scanned >= 12_288);

    let uploading: Vec<&SyncProgress> = events
        .iter()
        .filter(|p| p.phase == SyncPhase::Uploading)
        .collect();
    assert!(!uploading.is_empty());
    let upload_total = uploading[0].objects_total.expect("上传阶段应有对象总数");
    assert!(upload_total > 0);
    assert!(uploading[0].bytes_upload_total.unwrap_or(0) > 0);
    assert!(uploading
        .windows(2)
        .all(|w| w[0].objects_done <= w[1].objects_done));
    assert!(uploading.iter().all(|p| !p.detail.trim().is_empty()));
    let last_upload = uploading.last().unwrap();
    assert_eq!(last_upload.objects_done, upload_total);
    assert_eq!(last_upload.bytes_uploaded, last_upload.bytes_upload_total.unwrap());
    assert!(last_upload.items_total == Some(3));
    assert!(last_upload.files_total.unwrap_or(0) >= 2);

    assert!(events.iter().any(|p| p.phase == SyncPhase::Finalizing));
    assert!(
        remote.stored_objects().keys().any(|k| k.contains(&fullfold_core::sync::sha256_hex(&vec![7u8; 4096]))),
        "小文件已上传"
    );
    assert!(
        remote.stored_objects().keys().any(|k| k.contains(&fullfold_core::sync::sha256_hex(&vec![9u8; 8192]))),
        "大文件已上传"
    );
    // 完成后清理进度文件。
    assert!(fx.paths().load_progress().unwrap().is_none());
    let _ = (small, large);
}

#[test]
fn pause_stops_at_boundary_persists_progress_and_resume_does_not_reupload() {
    let fx = Fixture::new(2);
    let first_id = {
        let mut dirs = Vec::new();
        find_item_dirs(&fx.root, &mut dirs);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(dirs[0].join("item.json")).unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    };
    for i in 0..14 {
        let mut bytes = vec![0u8; 2048];
        bytes[0] = i as u8;
        bytes[1] = 0xA5;
        write_item_asset(
            &fx.root,
            &first_id,
            &format!("files/chunk-{i:02}.bin"),
            &bytes,
        );
    }

    let remote = Arc::new(MemoryRemote::new());
    let probe = remote_wrapper(&remote);
    let mut control = TestControl::new();
    control.pause_after_upload_done = Some(2);
    let paused = fx
        .engine()
        .sync_once_with(&probe, NOW, &control)
        .expect("暂停不是错误");
    assert_eq!(paused.status, SyncOutcomeStatus::Paused);
    assert!(paused.summary.contains("已保留上传进度"));
    assert!(remote.head().is_none(), "暂停必须发生在 head 写入之前");
    // 暂停不是失败：不写 last_error，不把暂停态落盘为失败。
    let state = fx.paths().load_state().unwrap();
    assert!(state.last_error.is_none());
    assert!(state.paused == false);

    let progress_state = fx
        .paths()
        .load_progress()
        .unwrap()
        .expect("暂停后应保留 sync-progress.json");
    assert_eq!(progress_state.phase, SyncPhase::Uploading);
    assert!(!progress_state.completed_objects.is_empty());
    assert!(progress_state.objects_total.unwrap_or(0) > progress_state.completed_objects.len());
    let stored = remote.stored_objects();
    for key in &progress_state.completed_objects {
        assert!(
            stored.contains_key(key),
            "断点记录的已完成对象必须已在远端存在：{key}"
        );
    }

    // 恢复：全新引擎 + 清空暂停令牌；已记录对象不得重传。
    let put_before = remote.put_object_log().len();
    let resume_control = TestControl::new();
    let outcome = fx
        .engine()
        .sync_once_with(&probe, NOW + 1_000, &resume_control)
        .expect("恢复同步成功");
    assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert!(remote.head().is_some());
    let reuploaded: BTreeSet<String> = remote.put_object_log()[put_before..]
        .iter()
        .map(|(key, _)| key.relative_path())
        .collect();
    for key in &progress_state.completed_objects {
        assert!(
            !reuploaded.contains(key),
            "恢复后不应重传已完成对象：{key}"
        );
    }
    assert!(
        fx.paths().load_progress().unwrap().is_none(),
        "完成后清理进度文件"
    );
}

#[test]
fn progress_file_roundtrip_corruption_tolerance_and_failure_resume() {
    let fx = Fixture::new(1);
    let id = {
        let mut dirs = Vec::new();
        find_item_dirs(&fx.root, &mut dirs);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(dirs[0].join("item.json")).unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    };
    for i in 0..8 {
        let mut bytes = vec![0u8; 4096];
        bytes[0] = i as u8;
        write_item_asset(&fx.root, &id, &format!("files/a-{i}.bin"), &bytes);
    }
    let paths = fx.paths();
    // 显式 roundtrip。
    let sample = SyncProgressState {
        v: SYNC_PROGRESS_VERSION,
        library_id: fx.library_id.clone(),
        phase: SyncPhase::Uploading,
        items_scanned: 1,
        files_scanned: 8,
        bytes_scanned: 32_768,
        items_total: Some(1),
        files_total: Some(8),
        bytes_total: Some(32_768),
        objects_done: 3,
        objects_total: Some(9),
        bytes_uploaded: 12_288,
        bytes_upload_total: Some(36_864),
        completed_objects: vec!["b/aaa".into(), "b/bbb".into()],
        skipped_oversize: vec![SkippedOversize {
            path: "2026/01/x/files/huge.bin".into(),
            size: MAX_FILE_BYTES + 1,
        }],
        updated_ms: NOW,
    };
    paths.save_progress(&sample).unwrap();
    assert_eq!(paths.load_progress().unwrap(), Some(sample));
    // 损坏文件按不存在处理，不炸。
    fs::write(paths.progress_path(), b"{not valid json").unwrap();
    assert!(paths.load_progress().unwrap().is_none());
    paths.clear_progress().unwrap();
    assert!(paths.load_progress().unwrap().is_none());

    // 首次上传中途遇到远端错误：保留进度文件；损坏后重启仍凭远端存在性跳过而不重传。
    let remote = Arc::new(MemoryRemote::new());
    let mut failing = ProbeRemote::new(remote.clone());
    failing.fail_put_at = Some(4);
    failing.fail_error = Some(RemoteError::new(RemoteErrorKind::Server { status: 503 }));
    let err = fx
        .engine()
        .sync_once_with(&failing, NOW, &TestControl::new())
        .unwrap_err();
    assert!(matches!(
        err,
        SyncError::Remote(RemoteError {
            kind: RemoteErrorKind::Server { status: 503 }
        })
    ));
    let interrupted = paths.load_progress().unwrap().expect("失败后应保留断点进度");
    assert!(!interrupted.completed_objects.is_empty());
    assert!(remote.head().is_none());

    // 模拟强退损坏进度文件：按不存在处理，但远端存在性校验仍避免重传。
    fs::write(paths.progress_path(), b"corrupted-progress").unwrap();
    let before_keys: BTreeSet<String> = remote.stored_objects().keys().cloned().collect();
    let put_before = remote.put_object_log().len();
    let ok_probe = remote_wrapper(&remote);
    let outcome = fx
        .engine()
        .sync_once_with(&ok_probe, NOW + 2_000, &TestControl::new())
        .expect("损坏进度文件不阻断续传");
    assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let after_put: BTreeSet<String> = remote.put_object_log()[put_before..]
        .iter()
        .map(|(key, _)| key.relative_path())
        .collect();
    assert!(
        after_put.is_disjoint(&before_keys),
        "已存在对象不得重传：{:?}",
        after_put.intersection(&before_keys).collect::<Vec<_>>()
    );
    assert!(paths.load_progress().unwrap().is_none());
}

#[test]
fn upload_concurrency_and_memory_budget_are_bounded() {
    assert!((2..=4).contains(&DEFAULT_UPLOAD_CONCURRENCY));
    assert!(MAX_UPLOAD_BUFFER_BYTES <= 64 * 1024 * 1024);
    let noop = NoopSyncControl;
    assert_eq!(noop.upload_concurrency(), DEFAULT_UPLOAD_CONCURRENCY);
    assert_eq!(noop.max_upload_buffer_bytes(), MAX_UPLOAD_BUFFER_BYTES);

    let fx = Fixture::new(1);
    let id = {
        let mut dirs = Vec::new();
        find_item_dirs(&fx.root, &mut dirs);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(dirs[0].join("item.json")).unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    };
    let file_size = 200 * 1024usize;
    for i in 0..6 {
        let mut bytes = vec![(i as u8).wrapping_mul(17); file_size];
        bytes[0] = i as u8;
        bytes[1] = 0x5A;
        write_item_asset(&fx.root, &id, &format!("files/big-{i}.bin"), &bytes);
    }
    let remote = Arc::new(MemoryRemote::new());
    let mut probe = remote_wrapper(&remote);
    probe.delay_ms = 25;
    let mut control = TestControl::new();
    control.concurrency = Some(4);
    control.max_buffer = Some(450 * 1024);
    let outcome = fx
        .engine()
        .sync_once_with(&probe, NOW, &control)
        .expect("上传成功");
    assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let peak = probe.stats.peak_large.load(Ordering::SeqCst);
    let peak_bytes = probe.stats.peak_large_bytes.load(Ordering::SeqCst);
    assert!(peak >= 2, "应确实并发上传（peak={peak}）");
    assert!(peak <= 2, "450KiB 预算下 200KiB 对象最多并发 2 个（peak={peak}）");
    assert!(
        peak_bytes <= 450 * 1024,
        "同时驻留上传缓冲不得超过预算：{peak_bytes}"
    );

    // 限流错误原样透传，不被并发层包装或吞掉。
    let fx2 = Fixture::new(1);
    let id2 = {
        let mut dirs = Vec::new();
        find_item_dirs(&fx2.root, &mut dirs);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(dirs[0].join("item.json")).unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    };
    for i in 0..5 {
        let mut bytes = vec![3u8; 1024];
        bytes[0] = i as u8;
        write_item_asset(&fx2.root, &id2, &format!("files/r-{i}.bin"), &bytes);
    }
    let remote2 = Arc::new(MemoryRemote::new());
    let mut limited = remote_wrapper(&remote2);
    limited.fail_put_at = Some(2);
    limited.fail_error = Some(RemoteError::new(RemoteErrorKind::RateLimited {
        retry_after: Some(Duration::from_secs(7)),
    }));
    let paused_control = TestControl::new();
    limited.pause_flag = Some(paused_control.pause.clone());
    let err = fx2
        .engine()
        .sync_once_with(&limited, NOW, &paused_control)
        .unwrap_err();
    assert_eq!(
        err,
        SyncError::Remote(RemoteError::new(RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(7)),
        })),
        "并发暂停不得把真远端限流错误吞成 Paused"
    );
    assert!(
        paused_control.pause.load(Ordering::SeqCst),
        "测试确实在错误发生瞬间同时置位了暂停令牌"
    );
    let failed_state = fx2.paths().load_state().unwrap();
    assert!(
        failed_state
            .last_error
            .as_deref()
            .is_some_and(|message| message.contains("限流")),
        "真远端错误必须照常记录，不被暂停吞掉：{:?}",
        failed_state.last_error
    );
}

#[test]
fn oversize_files_are_skipped_without_blocking_rest_and_remain_untouched() {
    let fx = Fixture::new(2);
    let id = {
        let mut dirs = Vec::new();
        find_item_dirs(&fx.root, &mut dirs);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(dirs[0].join("item.json")).unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    };
    let huge_size = MAX_FILE_BYTES + 1;
    let (huge_rel, huge_path) = write_sparse(&fx.root, &id, "files/huge.bin", huge_size);
    let ok_rel = write_item_asset(&fx.root, &id, "files/ok.txt", b"hello-ok");
    let huge_before = fs::metadata(&huge_path).unwrap().len();
    let ok_before = fs::metadata(fx.root.join(&ok_rel)).unwrap().len();

    let remote = Arc::new(MemoryRemote::new());
    let probe = remote_wrapper(&remote);
    let control = TestControl::new();
    let outcome = fx
        .engine()
        .sync_once_with(&probe, NOW, &control)
        .expect("单文件超限不应中断整库同步");
    assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let expected_note = oversize_notice(1);
    assert!(outcome.summary.contains(&expected_note), "{}", outcome.summary);
    let tree = {
        let head = remote.head().unwrap().head;
        let commit_bytes = remote
            .stored_object(&ObjectKey::Commit(head.commit).relative_path())
            .unwrap();
        let commit = Commit::parse(&commit_bytes).unwrap();
        let tree_bytes = remote
            .stored_object(&ObjectKey::Tree(commit.tree).relative_path())
            .unwrap();
        Tree::parse(&tree_bytes).unwrap()
    };
    let paths: BTreeSet<&str> = tree.entries.iter().map(|e| e.path.as_str()).collect();
    assert!(!paths.contains(huge_rel.as_str()), "超限文件不得进入远端树");
    assert!(paths.contains(ok_rel.as_str()), "其余资产应正常上传");
    assert_eq!(tree.entries.iter().filter(|e| e.path.ends_with("/item.json")).count(), 2);
    let stored = remote.stored_objects();
    assert!(stored.keys().any(|k| k.contains(&sha256_hex(b"hello-ok"))));

    let state = fx.paths().load_state().unwrap();
    assert_eq!(
        state.skipped_oversize,
        vec![SkippedOversize {
            path: huge_rel.clone(),
            size: huge_size
        }]
    );
    assert_eq!(state.last_sync_summary.as_deref().map(|s| s.contains(&expected_note)), Some(true));
    // 本地原件绝不删改。
    assert_eq!(fs::metadata(&huge_path).unwrap().len(), huge_before);
    assert_eq!(fs::metadata(fx.root.join(&ok_rel)).unwrap().len(), ok_before);

    // 再次同步：其余内容已最新，但不得假报「已是最新」而隐藏超限跳过。
    let again = fx
        .engine()
        .sync_once_with(&probe, NOW + 1_000, &TestControl::new())
        .expect("二次同步成功");
    assert_eq!(again.status, SyncOutcomeStatus::UpToDate);
    assert!(again.summary.contains(&expected_note), "{}", again.summary);
    assert_eq!(
        fx.paths().load_state().unwrap().skipped_oversize.len(),
        1
    );
}

#[test]
fn oversize_video_not_scanned_when_video_sync_disabled() {
    let fx = Fixture::new(1);
    let id = {
        let mut dirs = Vec::new();
        find_item_dirs(&fx.root, &mut dirs);
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(dirs[0].join("item.json")).unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    };
    let dir = item_dir(&fx.root, &id);
    let video_rel = "files/videos/huge.mp4";
    let video_path = dir.join(video_rel);
    fs::create_dir_all(video_path.parent().unwrap()).unwrap();
    File::create(&video_path)
        .unwrap()
        .set_len(MAX_FILE_BYTES + 1)
        .unwrap();
    let item_path = dir.join("item.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&item_path).unwrap()).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .insert("video_file".into(), serde_json::json!(video_rel));
    fs::write(&item_path, serde_json::to_vec(&value).unwrap()).unwrap();

    let remote = Arc::new(MemoryRemote::new());
    let probe = remote_wrapper(&remote);
    // 默认 sync_videos=false：超限视频本就不扫描，不阻断、不报超限。
    let outcome = fx
        .engine()
        .sync_once_with(&probe, NOW, &TestControl::new())
        .expect("未勾选视频时超限视频不得阻断同步");
    assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert!(!outcome.summary.contains("超过 1 GiB"));
    assert!(fx.paths().load_state().unwrap().skipped_oversize.is_empty());
    assert_eq!(fs::metadata(&video_path).unwrap().len(), MAX_FILE_BYTES + 1);
    assert!(remote.head().is_some());
}
