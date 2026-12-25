//! 云同步真实进度、暂停控制、上传并发/内存预算与断点进度状态。
//!
//! 进度状态文件位于图库外的 `<config_dir>/sync/libraries/<id>/sync-progress.json`，
//! 损坏或缺失一律按「不存在」处理；完成/断开/切库时清理。

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::sync::state::{SyncError, SyncPaths};

/// 进度状态文件 schema 版本。
pub const SYNC_PROGRESS_VERSION: u32 = 1;
/// 默认上传并发数（有界 2–4 区间内取 3）。
pub const DEFAULT_UPLOAD_CONCURRENCY: usize = 3;
/// 上传并发硬上限。
pub const MAX_UPLOAD_CONCURRENCY: usize = 8;
/// 上传缓冲内存上限（64 MiB）。
pub const MAX_UPLOAD_BUFFER_BYTES: u64 = 64 * 1024 * 1024;
/// 进度文件未强制落盘时，每完成多少个对象落盘一次。
pub const PROGRESS_FLUSH_EVERY: usize = 8;
/// 进度文件未强制落盘时的最小落盘间隔（毫秒）。
pub const PROGRESS_FLUSH_INTERVAL_MS: u64 = 500;

/// 同步阶段（脱敏，无任何路径/密钥）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncPhase {
    /// 扫描本机图库。
    #[default]
    Scanning,
    /// 上传内容对象。
    Uploading,
    /// 读取/下载云端变更。
    Downloading,
    /// 写入 tree/commit/head 收尾。
    Finalizing,
}

impl SyncPhase {
    /// 面向用户的脱敏阶段说明。
    pub fn detail(self) -> &'static str {
        match self {
            Self::Scanning => "正在扫描本机图库",
            Self::Uploading => "正在上传",
            Self::Downloading => "正在读取云端变更",
            Self::Finalizing => "正在写入同步提交",
        }
    }
}

/// 超限跳过提示文案（单一真相源，界面/摘要共用）。
pub fn oversize_notice(count: usize) -> String {
    format!("{count} 个文件超过 1 GiB 未上传（本地原件保留）")
}

/// 超过单文件上限（1 GiB）被跳过的文件（本地原件保留）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedOversize {
    /// 相对库根路径。
    pub path: String,
    /// 文件字节数。
    pub size: u64,
}

/// 一次同步的实时进度快照（经 `SyncControl::on_progress` 回报给调用方）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncProgress {
    /// 当前阶段。
    pub phase: SyncPhase,
    /// 已扫描条目数。
    pub items_scanned: usize,
    /// 已扫描文件数。
    pub files_scanned: usize,
    /// 已扫描文件字节数。
    pub bytes_scanned: u64,
    /// 扫描条目总数（扫描阶段未知为 `None`）。
    pub items_total: Option<usize>,
    /// 扫描文件总数（扫描阶段未知为 `None`）。
    pub files_total: Option<usize>,
    /// 扫描字节总数（未知为 `None`）。
    pub bytes_total: Option<u64>,
    /// 已完成上传对象数。
    pub objects_done: usize,
    /// 上传对象总数（未知为 `None`）。
    pub objects_total: Option<usize>,
    /// 已上传原始字节数。
    pub bytes_uploaded: u64,
    /// 待上传原始字节总数（未知为 `None`）。
    pub bytes_upload_total: Option<u64>,
    /// 脱敏阶段说明。
    pub detail: String,
}

/// 持久化的断点续传进度（`sync-progress.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncProgressState {
    /// schema 版本。
    pub v: u32,
    /// 所属图库 ID。
    pub library_id: String,
    /// 当前阶段。
    pub phase: SyncPhase,
    /// 已扫描条目数。
    pub items_scanned: usize,
    /// 已扫描文件数。
    pub files_scanned: usize,
    /// 已扫描字节数。
    pub bytes_scanned: u64,
    /// 扫描条目总数。
    pub items_total: Option<usize>,
    /// 扫描文件总数。
    pub files_total: Option<usize>,
    /// 扫描字节总数。
    pub bytes_total: Option<u64>,
    /// 已完成上传对象数。
    pub objects_done: usize,
    /// 上传对象总数。
    pub objects_total: Option<usize>,
    /// 已上传字节数。
    pub bytes_uploaded: u64,
    /// 待上传字节总数。
    pub bytes_upload_total: Option<u64>,
    /// 已完成对象键（`ObjectKey::relative_path()`，排序去重）。
    pub completed_objects: Vec<String>,
    /// 超限被跳过文件列表。
    pub skipped_oversize: Vec<SkippedOversize>,
    /// 最近更新时间（Unix 毫秒）。
    pub updated_ms: i64,
}

impl Default for SyncProgressState {
    fn default() -> Self {
        Self {
            v: SYNC_PROGRESS_VERSION,
            library_id: String::new(),
            phase: SyncPhase::Scanning,
            items_scanned: 0,
            files_scanned: 0,
            bytes_scanned: 0,
            items_total: None,
            files_total: None,
            bytes_total: None,
            objects_done: 0,
            objects_total: None,
            bytes_uploaded: 0,
            bytes_upload_total: None,
            completed_objects: Vec::new(),
            skipped_oversize: Vec::new(),
            updated_ms: 0,
        }
    }
}

impl SyncProgressState {
    /// 转为运行期进度快照。
    pub fn to_progress(&self) -> SyncProgress {
        SyncProgress {
            phase: self.phase,
            items_scanned: self.items_scanned,
            files_scanned: self.files_scanned,
            bytes_scanned: self.bytes_scanned,
            items_total: self.items_total,
            files_total: self.files_total,
            bytes_total: self.bytes_total,
            objects_done: self.objects_done,
            objects_total: self.objects_total,
            bytes_uploaded: self.bytes_uploaded,
            bytes_upload_total: self.bytes_upload_total,
            detail: self.phase.detail().to_string(),
        }
    }
}

/// 同步引擎控制接口：暂停令牌、进度回调与上传资源预算。
///
/// 所有方法都需要线程安全（上传阶段由有界工作线程并发回调）。
pub trait SyncControl: Send + Sync {
    /// 是否已请求暂停（安全边界停下，不算失败）。
    fn is_paused(&self) -> bool {
        false
    }

    /// 收到一次进度更新（调用方负责节流/转发）。
    fn on_progress(&self, _progress: &SyncProgress) {}

    /// 上传并发上限（默认 [`DEFAULT_UPLOAD_CONCURRENCY`]，引擎内部夹到 1..=8）。
    fn upload_concurrency(&self) -> usize {
        DEFAULT_UPLOAD_CONCURRENCY
    }

    /// 上传阶段同时驻留的缓冲内存上限（默认 64 MiB）。
    fn max_upload_buffer_bytes(&self) -> u64 {
        MAX_UPLOAD_BUFFER_BYTES
    }
}

/// 默认空控制：不暂停、不回报、默认预算。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopSyncControl;

impl SyncControl for NoopSyncControl {}

struct TrackerInner {
    state: SyncProgressState,
    completed: BTreeSet<String>,
    dirty: usize,
    last_flush: Instant,
}

/// 同步过程中的进度记录器：维护内存计数、节流落盘并回调 `SyncControl`。
pub(crate) struct ProgressTracker<'a> {
    paths: &'a SyncPaths,
    control: &'a dyn SyncControl,
    now_ms: i64,
    inner: Mutex<TrackerInner>,
    emit_lock: Mutex<()>,
}

impl<'a> ProgressTracker<'a> {
    /// 创建记录器并加载已有断点进度（损坏/缺失按不存在处理）。
    pub(crate) fn new(
        paths: &'a SyncPaths,
        library_id: &str,
        control: &'a dyn SyncControl,
        now_ms: i64,
    ) -> Self {
        let loaded = paths.load_progress().ok().flatten();
        let mut state = loaded.unwrap_or_default();
        state.v = SYNC_PROGRESS_VERSION;
        state.library_id = library_id.to_string();
        let completed: BTreeSet<String> = state.completed_objects.iter().cloned().collect();
        Self {
            paths,
            control,
            now_ms,
            inner: Mutex::new(TrackerInner {
                state,
                completed,
                dirty: 0,
                last_flush: Instant::now(),
            }),
            emit_lock: Mutex::new(()),
        }
    }

    /// 当前已持久化/确认完成的对象键集合（`relative_path`）。
    pub(crate) fn completed_keys(&self) -> BTreeSet<String> {
        self.lock().completed.clone()
    }

    /// 某个对象键是否已确认完成。
    pub(crate) fn is_completed(&self, key: &str) -> bool {
        self.lock().completed.contains(key)
    }

    /// 当前已知的超限跳过列表。
    pub(crate) fn skipped_oversize(&self) -> Vec<SkippedOversize> {
        self.lock().state.skipped_oversize.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TrackerInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 进入扫描阶段：计数清零、保留已完成对象与累计上传字节。
    pub(crate) fn begin_scan(&self) {
        let _emit_guard = self
            .emit_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let progress = {
            let mut inner = self.lock();
            let state = &mut inner.state;
            state.phase = SyncPhase::Scanning;
            state.items_scanned = 0;
            state.files_scanned = 0;
            state.bytes_scanned = 0;
            state.items_total = None;
            state.files_total = None;
            state.bytes_total = None;
            state.objects_done = 0;
            state.objects_total = None;
            state.bytes_upload_total = None;
            state.updated_ms = self.now_ms;
            state.to_progress()
        };
        self.flush(true);
        self.emit(&progress);
    }

    /// 更新扫描计数（单调递增），按需落盘并回报进度。
    pub(crate) fn scan_update(&self, items: usize, files: usize, bytes: u64) {
        let _emit_guard = self
            .emit_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let progress = {
            let mut inner = self.lock();
            inner.state.items_scanned = inner.state.items_scanned.max(items);
            inner.state.files_scanned = inner.state.files_scanned.max(files);
            inner.state.bytes_scanned = inner.state.bytes_scanned.max(bytes);
            inner.state.updated_ms = self.now_ms;
            inner.dirty += 1;
            inner.state.to_progress()
        };
        self.maybe_flush();
        self.emit(&progress);
    }

    /// 进入上传阶段并设置总量。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin_upload(
        &self,
        items_total: usize,
        files_total: usize,
        bytes_total: u64,
        objects_total: usize,
        bytes_upload_total: u64,
        bytes_completed_before: u64,
        skipped_oversize: &[SkippedOversize],
    ) {
        let _emit_guard = self
            .emit_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let progress = {
            let mut inner = self.lock();
            let state = &mut inner.state;
            state.phase = SyncPhase::Uploading;
            state.items_total = Some(items_total);
            state.files_total = Some(files_total);
            state.bytes_total = Some(bytes_total);
            state.objects_total = Some(objects_total);
            state.objects_done = 0;
            state.bytes_upload_total = Some(bytes_upload_total);
            state.bytes_uploaded = bytes_completed_before.min(bytes_upload_total);
            state.skipped_oversize = skipped_oversize.to_vec();
            state.updated_ms = self.now_ms;
            state.to_progress()
        };
        self.flush(true);
        self.emit(&progress);
    }

    /// 进入读取云端变更阶段（保留已完成断点与上传字节）。
    pub(crate) fn begin_download(&self) {
        let _emit_guard = self
            .emit_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let progress = {
            let mut inner = self.lock();
            let state = &mut inner.state;
            state.phase = SyncPhase::Downloading;
            state.updated_ms = self.now_ms;
            state.to_progress()
        };
        self.flush(true);
        self.emit(&progress);
    }

    /// 进入收尾阶段（tree/commit/head 写入前）。
    pub(crate) fn begin_finalizing(&self) {
        let _emit_guard = self
            .emit_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let progress = {
            let mut inner = self.lock();
            let state = &mut inner.state;
            state.phase = SyncPhase::Finalizing;
            state.updated_ms = self.now_ms;
            state.to_progress()
        };
        self.flush(true);
        self.emit(&progress);
    }

    /// 记录一个对象完成（上传成功/已存在/断点已完成），并回报进度。
    pub(crate) fn record_object_done(&self, key: Option<&str>, uploaded_bytes: u64) {
        let _emit_guard = self
            .emit_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let progress = {
            let mut inner = self.lock();
            if let Some(key) = key {
                if inner.completed.insert(key.to_string()) {
                    inner.dirty += 1;
                }
            }
            inner.state.objects_done = inner.state.objects_done.saturating_add(1);
            inner.state.bytes_uploaded = inner
                .state
                .bytes_uploaded
                .saturating_add(uploaded_bytes);
            inner.state.updated_ms = self.now_ms;
            let completed: Vec<String> = inner.completed.iter().cloned().collect();
            inner.state.completed_objects = completed;
            inner.dirty += 1;
            inner.state.to_progress()
        };
        self.maybe_flush();
        self.emit(&progress);
    }

    fn maybe_flush(&self) {
        let should = {
            let inner = self.lock();
            inner.dirty >= PROGRESS_FLUSH_EVERY
                || inner.last_flush.elapsed() >= Duration::from_millis(PROGRESS_FLUSH_INTERVAL_MS)
        };
        if should {
            self.flush(false);
        }
    }

    /// 把当前进度写入 `sync-progress.json`（失败静默，不影响同步主流程）。
    pub(crate) fn flush(&self, force: bool) {
        let snapshot = {
            let mut inner = self.lock();
            let should = force
                || inner.dirty >= PROGRESS_FLUSH_EVERY
                || inner.last_flush.elapsed() >= Duration::from_millis(PROGRESS_FLUSH_INTERVAL_MS);
            if !should {
                return;
            }
            inner.dirty = 0;
            inner.last_flush = Instant::now();
            inner.state.v = SYNC_PROGRESS_VERSION;
            inner.state.updated_ms = self.now_ms;
            inner.state.clone()
        };
        let _ = self.paths.save_progress(&snapshot);
    }

    /// 同步成功完成：清理进度文件。
    pub(crate) fn finish_clear(&self) {
        let _ = self.paths.clear_progress();
    }

    fn emit(&self, progress: &SyncProgress) {
        self.control.on_progress(progress);
    }
}

/// 供错误路径使用：判断错误是否表示暂停（不是失败）。
pub(crate) fn is_paused_error(error: &SyncError) -> bool {
    matches!(error, SyncError::Paused)
}
