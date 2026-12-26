//! 云同步的库外本地状态、首次备份、同步日志与错误模型。
//!
//! 所有同步状态都放在**图库目录之外**的 `<config_dir>/sync/` 下，绝不写入被同步的
//! 图库目录（`item.json` / `library.json` 之外不产生任何同步状态文件）：
//!
//! - `device.json`：设备稳定身份；
//! - `libraries/<library_id>/state.json`：每个图库的同步开关、基线、日志与历史索引；
//! - `libraries/<library_id>/conflicts/`：冲突草稿（仅提供路径与原子读写/列/删 helper）；
//! - `libraries/<library_id>/backups/`：首次开启同步前的轻量元数据备份；
//! - `libraries/<library_id>/cache/`：M1c 缓存 tree/commit 对象的预留目录。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::api::CoreError;
use crate::sync::protocol::sha256_hex;
use crate::sync::remote::RemoteError;
use crate::sync::progress::{SkippedOversize, SyncProgressState, SYNC_PROGRESS_VERSION};
use crate::sync::protocol::ProtocolError;
use crate::sync::snapshot::ItemTombstone;
use crate::sync_manifest::{is_excluded_path, normalize_rel_path};
use crate::util::{atomic_write, atomic_write_json, lock_file, new_id, now_ms};

/// 版本历史索引保留天数。
pub const VERSION_HISTORY_RETENTION_DAYS: u64 = 30;
/// 删除墓碑保留天数；只有超过该天数且所有活跃设备都见过时才清理。
pub const TOMBSTONE_RETENTION_DAYS: u64 = 30;
/// 判定离线分叉的时间差阈值：双方条目更新时间相差超过 5 分钟才可能记录真冲突。
pub const CONFLICT_OFFLINE_GAP_MS: i64 = 5 * 60 * 1000;
/// 判定真冲突的最小改动块数：双方正文相对基线各至少改动 3 块。
pub const CONFLICT_MIN_CHANGED_BLOCKS: usize = 3;
/// 同步日志最多保留条数。
pub const MAX_SYNC_LOG_ENTRIES: usize = 50;
/// 设备身份 JSON 的当前 schema 版本。
pub const DEVICE_IDENTITY_VERSION: u32 = 1;
/// 图库同步状态 JSON 的当前 schema 版本。
pub const LIBRARY_STATE_VERSION: u32 = 1;
/// 首次备份清单 JSON 的当前 schema 版本。
pub const BACKUP_MANIFEST_VERSION: u32 = 1;
/// 冲突草稿文件名前缀。
pub const CONFLICT_ID_PREFIX: &str = "cf";

/// 同步数据层的统一错误类型。
///
/// `Display` 与 [`SyncError::human_message`] 都不包含任何密钥、令牌或认证头。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// 本地文件系统读写失败。
    Io(String),
    /// JSON 序列化或解析失败。
    Json(String),
    /// 核心库返回的错误（详情见消息文本，不含密钥）。
    Core(String),
    /// 远端存储错误。
    Remote(RemoteError),
    /// 协议对象或对象键错误。
    Protocol(ProtocolError),
    /// 图库或本地状态正被其他写操作占用。
    Locked(String),
    /// 单个文件超过协议上限（1 GiB）。
    TooLarge {
        /// 相对库根（或备份内）的路径。
        path: String,
        /// 实际字节数。
        size: u64,
    },
    /// 同步数据或路径非法。
    Invalid(String),
    /// 需要用户裁决的同步冲突。
    Conflict(String),
    /// 用户暂停了同步（安全边界停止，不是失败）。
    Paused,
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(message) => write!(f, "同步数据读写失败：{message}"),
            Self::Json(message) => write!(f, "同步数据 JSON 异常：{message}"),
            Self::Core(message) => write!(f, "图库操作失败：{message}"),
            Self::Remote(error) => write!(f, "{}", error.human_message()),
            Self::Protocol(error) => write!(f, "{error}"),
            Self::Locked(message) => write!(f, "同步状态被占用：{message}"),
            Self::TooLarge { path, size } => {
                write!(f, "文件过大无法同步：{path}（{size} 字节）")
            }
            Self::Invalid(message) => write!(f, "同步数据无效：{message}"),
            Self::Conflict(message) => write!(f, "同步冲突：{message}"),
            Self::Paused => write!(f, "同步已暂停"),
        }
    }
}

impl std::error::Error for SyncError {}

impl SyncError {
    /// 面向用户的中文人话文案；不含任何密钥、令牌或认证头。
    pub fn human_message(&self) -> String {
        match self {
            Self::Io(_) => "读写同步数据失败，请稍后重试。".to_string(),
            Self::Json(_) => "同步数据格式异常，请重试或重新开启同步。".to_string(),
            Self::Core(_) => "图库读写失败，请确认图库可访问后重试。".to_string(),
            Self::Remote(error) => error.human_message(),
            Self::Protocol(error) => error.to_string(),
            Self::Locked(_) => "图库或同步状态正被其他操作占用，请稍后重试。".to_string(),
            Self::TooLarge { path, .. } => {
                format!("文件过大，无法同步：{path}（单文件上限 1 GiB）。")
            }
            Self::Invalid(_) => "同步数据无效，已停止本次同步。".to_string(),
            Self::Conflict(_) => "发现需要你确认的同步冲突。".to_string(),
            Self::Paused => "同步已暂停。".to_string(),
        }
    }

    /// 是否值得稍后原样重试；远端错误完全透传其重试判定。
    pub fn retryable(&self) -> bool {
        match self {
            Self::Remote(error) => error.is_retryable(),
            _ => false,
        }
    }
}

impl From<std::io::Error> for SyncError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<serde_json::Error> for SyncError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error.to_string())
    }
}

impl From<CoreError> for SyncError {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::Locked(message) => Self::Locked(message),
            CoreError::Io(error) => Self::Io(error.to_string()),
            other => Self::Core(other.to_string()),
        }
    }
}

impl From<RemoteError> for SyncError {
    fn from(error: RemoteError) -> Self {
        Self::Remote(error)
    }
}

impl From<ProtocolError> for SyncError {
    fn from(error: ProtocolError) -> Self {
        Self::Protocol(error)
    }
}

/// 本机设备稳定身份（`<config_dir>/sync/device.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceIdentity {
    /// schema 版本，当前为 1。
    #[serde(default = "default_device_version")]
    pub v: u32,
    /// 稳定设备 ID：`dev_<26 位 ULID>`。
    pub id: String,
    /// 设备可读名称。
    #[serde(default)]
    pub name: String,
    /// 创建时间（Unix 毫秒）。
    #[serde(default)]
    pub created_ms: i64,
}

fn default_device_version() -> u32 {
    DEVICE_IDENTITY_VERSION
}

impl DeviceIdentity {
    /// 读取已有设备身份；不存在时创建并原子写入。重复调用幂等返回同一身份。
    ///
    /// `fallback_name` 为空或全空白时使用 `"Fullfold 设备"`。
    pub fn load_or_create(config_dir: &Path, fallback_name: &str) -> Result<Self, SyncError> {
        let root = config_dir.join("sync");
        fs::create_dir_all(&root)?;
        let _guard = lock_file(&root.join("device.lock"))?;
        let path = root.join("device.json");
        if path.is_file() {
            let bytes = fs::read(&path)?;
            let mut device: DeviceIdentity = serde_json::from_slice(&bytes)?;
            if device.id.trim().is_empty() {
                device.id = new_id("dev");
                device.created_ms = now_ms();
                atomic_write_json(&path, &device)?;
            }
            if device.v == 0 {
                device.v = DEVICE_IDENTITY_VERSION;
            }
            return Ok(device);
        }
        let name = fallback_name.trim();
        let device = Self {
            v: DEVICE_IDENTITY_VERSION,
            id: new_id("dev"),
            name: if name.is_empty() {
                "Fullfold 设备".to_string()
            } else {
                name.to_string()
            },
            created_ms: now_ms(),
        };
        atomic_write_json(&path, &device)?;
        Ok(device)
    }
}

/// 保存下来的远端头部引用（`last_head`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedHead {
    /// 头部指向的提交哈希。
    pub commit: String,
    /// 提交序号。
    pub seq: u64,
}

/// 一次同步的日志摘要（`state.log` 最多保留 [`MAX_SYNC_LOG_ENTRIES`] 条）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncLogEntry {
    /// 记录时间（Unix 毫秒）。
    pub at_ms: i64,
    /// 本次同步摘要文案。
    pub summary: String,
    /// 上传条目数。
    pub uploaded_items: usize,
    /// 下载条目数。
    pub downloaded_items: usize,
    /// 上传文件数。
    pub uploaded_files: usize,
    /// 下载文件数。
    pub downloaded_files: usize,
    /// 冲突数。
    pub conflicts: usize,
}

/// 版本历史索引条目（`state.history`，按时间倒序，仅保留 30 天内）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryEntry {
    /// 提交哈希。
    pub commit: String,
    /// 树对象哈希。
    pub tree: String,
    /// 父提交列表。
    pub parents: Vec<String>,
    /// 提交时间（Unix 毫秒）。
    pub time_ms: i64,
    /// 设备 ID。
    pub device: String,
    /// 设备名称。
    pub device_name: String,
    /// 提交说明。
    pub message: String,
    /// 面向用户的摘要（如「上传 3 项」）。
    pub summary: String,
}

/// 每个图库的本地同步状态（`libraries/<library_id>/state.json`）。
///
/// 所有 serde 字段都带 `#[serde(default)]`；未知字段保存在 `extra` 中不报错。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrarySyncState {
    /// schema 版本，当前为 1。
    pub v: u32,
    /// 所属图库 ID（`lib_...`）。
    pub library_id: String,
    /// 是否开启云同步；新建状态默认开启。
    pub sync_enabled: bool,
    /// 用户是否暂停了同步。
    pub paused: bool,
    /// 同步范围选择（图像/剪藏/视频原文件）；默认图像开、剪藏开、视频关。
    pub sync_scope: crate::sync::scope::SyncScope,
    /// 显式开始状态门（仅 `Started` 允许上传；新建/缺失状态默认 `NotStarted`，旧状态文件迁移为 `Started`）。
    pub sync_start: crate::sync::scope::SyncStartState,
    /// 最近一次看到的远端头部。
    pub last_head: Option<SavedHead>,
    /// 最近一次成功同步对应的提交哈希（M1c 缓存 tree/commit 用）。
    pub baseline_commit: Option<String>,
    /// 最近一次成功同步对应的树哈希（M1c 缓存 tree/commit 用）。
    pub baseline_tree: Option<String>,
    /// 最近一次同步成功时间（Unix 毫秒）。
    pub last_sync_ms: Option<i64>,
    /// 最近一次同步摘要。
    pub last_sync_summary: Option<String>,
    /// 最近一次同步错误（人话文案，不含密钥）。
    pub last_error: Option<String>,
    /// 是否已完成首次开启同步前的本机元数据备份。
    pub backup_done: bool,
    /// 同步日志（最多 [`MAX_SYNC_LOG_ENTRIES`] 条，按时间正序保留最新）。
    pub log: Vec<SyncLogEntry>,
    /// 版本历史索引（按时间倒序，仅保留 [`VERSION_HISTORY_RETENTION_DAYS`] 天内）。
    pub history: Vec<HistoryEntry>,
    /// 删除墓碑载体（与 `meta/tombstones.json` 对应）。
    pub tombstones: Vec<ItemTombstone>,
    /// 最近一次同步因超过单文件 1 GiB 上限而跳过的文件（本地原件保留）。
    pub skipped_oversize: Vec<SkippedOversize>,
    /// 未知字段原样保留。
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for LibrarySyncState {
    fn default() -> Self {
        Self {
            v: LIBRARY_STATE_VERSION,
            library_id: String::new(),
            sync_enabled: true,
            paused: false,
            sync_scope: crate::sync::scope::SyncScope::default(),
            // fail-closed：无状态文件/新建状态默认未开始；旧状态文件有字段迁移为 Started。
            sync_start: crate::sync::scope::SyncStartState::NotStarted,
            last_head: None,
            baseline_commit: None,
            baseline_tree: None,
            last_sync_ms: None,
            last_sync_summary: None,
            last_error: None,
            backup_done: false,
            log: Vec::new(),
            history: Vec::new(),
            tombstones: Vec::new(),
            skipped_oversize: Vec::new(),
            extra: serde_json::Map::new(),
        }
    }
}

impl LibrarySyncState {
    /// 为指定图库创建默认状态：同步开启、视频同步关闭、无基线。
    pub fn new(library_id: impl Into<String>) -> Self {
        Self {
            library_id: library_id.into(),
            ..Self::default()
        }
    }

    /// 追加一条同步日志；只保留最新 [`MAX_SYNC_LOG_ENTRIES`] 条。
    pub fn push_log(&mut self, entry: SyncLogEntry) {
        self.log.push(entry);
        if self.log.len() > MAX_SYNC_LOG_ENTRIES {
            let excess = self.log.len() - MAX_SYNC_LOG_ENTRIES;
            self.log.drain(0..excess);
        }
    }

    /// 写入一条版本历史并清理过期记录（30 天外），按时间倒序排列。
    pub fn record_history(&mut self, entry: HistoryEntry, now_ms: i64) {
        self.history.push(entry);
        self.prune_history(now_ms);
    }

    /// 清理超过 [`VERSION_HISTORY_RETENTION_DAYS`] 天的历史，并保持时间倒序。
    pub fn prune_history(&mut self, now_ms: i64) {
        let retention_ms = VERSION_HISTORY_RETENTION_DAYS as i64 * 86_400_000;
        self.history
            .retain(|entry| now_ms.saturating_sub(entry.time_ms) <= retention_ms);
        self.history.sort_by(|a, b| {
            b.time_ms
                .cmp(&a.time_ms)
                .then_with(|| b.commit.cmp(&a.commit))
        });
    }

    /// 从磁盘读取状态；文件不存在返回默认（NotStarted）状态。未知字段保留在 `extra`。
    ///
    /// 旧库升级：已有合法旧状态文件缺 `sync_scope` 时按默认补（视频沿用旧
    /// `sync_videos`），缺 `sync_start` 时标记为 `Started`（已同步老用户不被强制停传）；
    /// 文件缺失/损坏由调用方回退默认 NotStarted（fail-closed）。
    pub fn load(path: &Path) -> Result<Self, SyncError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let bytes = fs::read(path)?;
        let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
        if let Some(obj) = value.as_object_mut() {
            let legacy_videos = obj.get("sync_videos").and_then(|v| v.as_bool());
            if !obj.contains_key("sync_scope") {
                let mut scope = crate::sync::scope::SyncScope::default();
                if let Some(videos) = legacy_videos {
                    scope.videos = videos;
                }
                obj.insert(
                    "sync_scope".to_string(),
                    serde_json::to_value(scope)?,
                );
            }
            if !obj.contains_key("sync_start") {
                obj.insert(
                    "sync_start".to_string(),
                    serde_json::Value::String("started".to_string()),
                );
            }
            obj.remove("sync_videos");
        }
        let mut state: Self = serde_json::from_value(value)?;
        if state.v == 0 {
            state.v = LIBRARY_STATE_VERSION;
        }
        Ok(state)
    }

    /// 原子写入状态到指定路径。
    pub fn save(&self, path: &Path) -> Result<(), SyncError> {
        atomic_write_json(path, self)?;
        Ok(())
    }
}

fn sanitize_dir_segment(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        let digest = sha256_hex(value.as_bytes());
        format!("lib_{}", &digest[..16])
    } else {
        cleaned
    }
}

fn sanitize_file_id(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        sha256_hex(value.as_bytes())[..16].to_string()
    } else {
        cleaned
    }
}

/// 某个图库的库外同步路径集合（位于 `<config_dir>/sync/libraries/<library_id>/`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPaths {
    /// 应用配置目录根（由调用方传入；测试传临时目录）。
    pub config_dir: PathBuf,
    /// 所属图库 ID（原样保存，用于状态内容）。
    pub library_id: String,
}

impl SyncPaths {
    /// 为指定图库构造路径集合；只做纯路径推导，不触碰磁盘。
    pub fn for_library(config_dir: impl Into<PathBuf>, library_id: impl Into<String>) -> Self {
        Self {
            config_dir: config_dir.into(),
            library_id: library_id.into(),
        }
    }

    /// `<config_dir>/sync`。
    pub fn sync_root(&self) -> PathBuf {
        self.config_dir.join("sync")
    }

    /// `<config_dir>/sync/device.json`。
    pub fn device_path(&self) -> PathBuf {
        self.sync_root().join("device.json")
    }

    /// `<config_dir>/sync/libraries/<library_id>`。
    pub fn library_dir(&self) -> PathBuf {
        self.sync_root()
            .join("libraries")
            .join(sanitize_dir_segment(&self.library_id))
    }

    /// `<library_dir>/state.json`。
    pub fn state_path(&self) -> PathBuf {
        self.library_dir().join("state.json")
    }

    /// `<library_dir>/conflicts/`。
    pub fn conflicts_dir(&self) -> PathBuf {
        self.library_dir().join("conflicts")
    }

    /// `<library_dir>/conflicts/resolved/`。
    pub fn resolved_conflicts_dir(&self) -> PathBuf {
        self.conflicts_dir().join("resolved")
    }

    /// `<library_dir>/conflicts/undo/`。
    pub fn undo_dir(&self) -> PathBuf {
        self.conflicts_dir().join("undo")
    }

    /// 某条已解决冲突的路径（`conflicts/resolved/<id>.json`）。
    pub fn resolved_conflict_path(&self, id: &str) -> PathBuf {
        self.resolved_conflicts_dir()
            .join(format!("{}.json", sanitize_file_id(id)))
    }

    /// 某条撤销记录的路径（`conflicts/undo/<token>.json`）。
    pub fn undo_path(&self, token: &str) -> PathBuf {
        self.undo_dir()
            .join(format!("{}.json", sanitize_file_id(token)))
    }

    /// `<library_dir>/backups/`。
    pub fn backups_dir(&self) -> PathBuf {
        self.library_dir().join("backups")
    }

    /// `<library_dir>/cache/`。
    pub fn cache_dir(&self) -> PathBuf {
        self.library_dir().join("cache")
    }

    /// `<library_dir>/sync-progress.json`：首次/中断同步的断点进度（图库外，可删重建）。
    pub fn progress_path(&self) -> PathBuf {
        self.library_dir().join("sync-progress.json")
    }

    /// 读取断点进度；不存在或文件损坏时返回 `Ok(None)`（不阻断同步）。
    pub fn load_progress(&self) -> Result<Option<SyncProgressState>, SyncError> {
        let path = self.progress_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let Ok(mut state) = serde_json::from_slice::<SyncProgressState>(&bytes) else {
            return Ok(None);
        };
        if state.v == 0 {
            state.v = SYNC_PROGRESS_VERSION;
        }
        if state.library_id.is_empty() {
            state.library_id = self.library_id.clone();
        }
        Ok(Some(state))
    }

    /// 原子写入断点进度。
    pub fn save_progress(&self, state: &SyncProgressState) -> Result<(), SyncError> {
        fs::create_dir_all(self.library_dir())?;
        atomic_write_json(&self.progress_path(), state)?;
        Ok(())
    }

    /// 清理断点进度（不存在视为成功）。
    pub fn clear_progress(&self) -> Result<(), SyncError> {
        match fs::remove_file(self.progress_path()) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// `<library_dir>/catalog-state.json`：catalog 发布增量状态（已上传内容地址、上次 manifest etag 与远端指纹）。
    pub fn catalog_state_path(&self) -> PathBuf {
        self.library_dir().join("catalog-state.json")
    }

    /// 创建同步根、图库状态目录、冲突目录、备份目录与缓存目录。
    pub fn ensure_dirs(&self) -> Result<(), SyncError> {
        fs::create_dir_all(self.library_dir())?;
        fs::create_dir_all(self.conflicts_dir())?;
        fs::create_dir_all(self.backups_dir())?;
        fs::create_dir_all(self.cache_dir())?;
        Ok(())
    }

    /// 读取该图库的状态；不存在时返回带本图库 ID 的默认状态。
    pub fn load_state(&self) -> Result<LibrarySyncState, SyncError> {
        let path = self.state_path();
        if !path.is_file() {
            return Ok(LibrarySyncState::new(self.library_id.clone()));
        }
        let mut state = LibrarySyncState::load(&path)?;
        if state.library_id.is_empty() {
            state.library_id = self.library_id.clone();
        }
        Ok(state)
    }

    /// 原子保存该图库的状态（自动创建目录）。
    pub fn save_state(&self, state: &LibrarySyncState) -> Result<(), SyncError> {
        fs::create_dir_all(self.library_dir())?;
        state.save(&self.state_path())
    }

    /// 某条冲突草稿的路径（`conflicts/<id>.json`）；`id` 会被安全化为文件名。
    pub fn conflict_path(&self, id: &str) -> PathBuf {
        self.conflicts_dir()
            .join(format!("{}.json", sanitize_file_id(id)))
    }

    /// 以原子写写入一条 JSON 冲突草稿（`conflicts/<id>.json`）。
    pub fn write_conflict_json<T: Serialize>(
        &self,
        id: &str,
        value: &T,
    ) -> Result<PathBuf, SyncError> {
        fs::create_dir_all(self.conflicts_dir())?;
        let path = self.conflict_path(id);
        atomic_write_json(&path, value)?;
        Ok(path)
    }

    /// 以原子写写入一条原始字节冲突草稿（`conflicts/<id>.json`）。
    pub fn write_conflict_raw(&self, id: &str, bytes: &[u8]) -> Result<PathBuf, SyncError> {
        fs::create_dir_all(self.conflicts_dir())?;
        let path = self.conflict_path(id);
        atomic_write(&path, bytes)?;
        Ok(path)
    }

    /// 列出全部冲突草稿文件（按文件名确定性排序）。
    pub fn list_conflicts(&self) -> Result<Vec<PathBuf>, SyncError> {
        let dir = self.conflicts_dir();
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("json") {
                out.push(path);
            }
        }
        out.sort();
        Ok(out)
    }

    /// 读取一条冲突草稿原始字节；不存在返回 `Ok(None)`。
    pub fn read_conflict(&self, id: &str) -> Result<Option<Vec<u8>>, SyncError> {
        let path = self.conflict_path(id);
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// 删除一条冲突草稿；返回是否确实删除了文件。
    pub fn delete_conflict(&self, id: &str) -> Result<bool, SyncError> {
        let path = self.conflict_path(id);
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

/// 首次备份结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    /// 备份目录（`backups/first-<created_ms>/`）。
    pub dir: PathBuf,
    /// 备份的条目 `item.json` 数量。
    pub items: usize,
    /// 备份文件总字节数（含库元数据）。
    pub bytes: u64,
    /// 备份创建时间（Unix 毫秒）。
    pub created_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupFile {
    sha256: String,
    bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupManifest {
    v: u32,
    created_ms: i64,
    items: usize,
    bytes: u64,
    files: BTreeMap<String, BackupFile>,
}

fn read_existing_backup(paths: &SyncPaths) -> Result<Option<BackupInfo>, SyncError> {
    let dir = paths.backups_dir();
    if !dir.is_dir() {
        return Ok(None);
    }
    let mut candidates: Vec<PathBuf> = fs::read_dir(&dir)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("first-"))
        })
        .collect();
    candidates.sort();
    for candidate in candidates {
        let manifest_path = candidate.join("manifest.json");
        if !manifest_path.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_slice::<BackupManifest>(&bytes) else {
            continue;
        };
        return Ok(Some(BackupInfo {
            dir: candidate,
            items: manifest.items,
            bytes: manifest.bytes,
            created_ms: manifest.created_ms,
        }));
    }
    Ok(None)
}

/// 首次备份瞬态 IO 重试的退避间隔（毫秒）；仅对明确的瞬态错误重试。
pub(crate) const BACKUP_IO_RETRY_DELAYS_MS: [u64; 4] = [20, 50, 120, 250];

/// 判断是否属于可安全重试的瞬态文件占用/拒绝访问错误。
///
/// Windows 上扫描器、索引器或其他进程短暂持有文件句柄时，读/改名/写入可能返回
/// `ERROR_ACCESS_DENIED (5)`、`ERROR_SHARING_VIOLATION (32)` 或
/// `ERROR_LOCK_VIOLATION (33)`；这些错误在短暂退避后重试同一操作即可恢复。
/// 非瞬态错误（不存在、磁盘满、权限永久拒绝等）不重试，保持原有失败语义。
fn is_transient_backup_io(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::Interrupted {
        return true;
    }
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 有界重试瞬态 IO 操作（首次 + 最多 4 次重试，总退避 440ms）。
fn retry_transient_backup_io<T>(
    mut op: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut attempt = 0usize;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(error)
                if attempt < BACKUP_IO_RETRY_DELAYS_MS.len()
                    && is_transient_backup_io(&error) =>
            {
                std::thread::sleep(Duration::from_millis(BACKUP_IO_RETRY_DELAYS_MS[attempt]));
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// [`retry_transient_backup_io`] 的核心库错误版本（原子写经 `CoreError::Io` 包装）。
fn retry_transient_backup_core<T>(
    mut op: impl FnMut() -> crate::api::Result<T>,
) -> crate::api::Result<T> {
    let mut attempt = 0usize;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(crate::api::CoreError::Io(error))
                if attempt < BACKUP_IO_RETRY_DELAYS_MS.len()
                    && is_transient_backup_io(&error) =>
            {
                std::thread::sleep(Duration::from_millis(BACKUP_IO_RETRY_DELAYS_MS[attempt]));
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// 首次开启同步前的本机轻量元数据备份。
///
/// 只复制每个条目目录的 `item.json`（保持相对库根路径）与 `<meta>/library.json`
/// （`meta_dir(root)` 兼容旧 `.tuxia`）到 `<config_dir>/sync/libraries/<id>/backups/first-<now_ms>/`，
/// 并附 `manifest.json`（相对路径 → SHA-256/字节数、条目数、总字节、创建时间）。
/// 不复制图片、视频、缓存、索引与密钥，不向图库目录写入任何文件。
/// 已完成过首次备份时幂等返回现有信息。
pub fn create_first_backup(
    root: &Path,
    paths: &SyncPaths,
    now_ms: i64,
) -> Result<BackupInfo, SyncError> {
    paths.ensure_dirs()?;
    if let Some(existing) = read_existing_backup(paths)? {
        return Ok(existing);
    }

    // 1. 收集需要备份的相对路径：Truth 条目 item.json 与库元数据。
    let mut rel_paths: BTreeSet<String> = BTreeSet::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else {
                return false;
            };
            let rel = normalize_rel_path(&rel.to_string_lossy());
            !is_excluded_path(&rel)
        })
    {
        let entry = entry.map_err(|error| SyncError::Io(error.to_string()))?;
        let file_type = entry.file_type();
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        if entry.file_name() != "item.json" {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = normalize_rel_path(&rel.to_string_lossy());
        if rel.is_empty() || is_excluded_path(&rel) {
            continue;
        }
        // 跳过根目录下的裸 item.json（不是条目目录）。
        if rel == "item.json" {
            continue;
        }
        rel_paths.insert(rel);
    }
    let meta = crate::meta_dir(root);
    let library_path = meta.join("library.json");
    if library_path.is_file() {
        if let Ok(rel) = library_path.strip_prefix(root) {
            let rel = normalize_rel_path(&rel.to_string_lossy());
            if !rel.is_empty() {
                rel_paths.insert(rel);
            }
        }
    }

    // 2. 在隐藏临时目录组装，最后原子改名发布。
    let final_dir = paths.backups_dir().join(format!("first-{now_ms}"));
    let temp_dir = paths
        .backups_dir()
        .join(format!(".first-{now_ms}.tmp-{}", crate::util::new_ulid()));
    if temp_dir.exists() {
        let _ = fs::remove_dir_all(&temp_dir);
    }
    retry_transient_backup_io(|| fs::create_dir_all(&temp_dir))?;

    let mut files: BTreeMap<String, BackupFile> = BTreeMap::new();
    let mut items = 0usize;
    let mut total_bytes = 0u64;
    let build = (|| -> Result<(), SyncError> {
        for rel in &rel_paths {
            let source = root.join(rel);
            let bytes = retry_transient_backup_io(|| fs::read(&source))?;
            let sha = sha256_hex(&bytes);
            let dest = temp_dir.join(rel);
            if let Some(parent) = dest.parent() {
                retry_transient_backup_io(|| fs::create_dir_all(parent))?;
            }
            // 备份目录先在隐藏临时目录组装，全部成功且写完 manifest 后才整体原子改名发布；
            // 因此临时目录内直接写文件即可，无需对每个 item.json 做 temp+fsync+rename。
            // 这大幅缩短 50k 级备份耗时与文件句柄/改名次数（Windows 扫描器干扰窗口），
            // 且失败时整个临时目录仍会被清理，不会发布半成品备份。
            retry_transient_backup_io(|| fs::write(&dest, &bytes))?;
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            if rel.ends_with("/item.json") || rel == "item.json" {
                items += 1;
            }
            files.insert(
                rel.clone(),
                BackupFile {
                    sha256: sha,
                    bytes: bytes.len() as u64,
                },
            );
        }
        let manifest = BackupManifest {
            v: BACKUP_MANIFEST_VERSION,
            created_ms: now_ms,
            items,
            bytes: total_bytes,
            files,
        };
        retry_transient_backup_core(|| atomic_write_json(&temp_dir.join("manifest.json"), &manifest))?;
        Ok(())
    })();
    if let Err(error) = build {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(error);
    }

    // 另一个不完整目录（无 manifest）占用了同名位置时清理后重试。
    if final_dir.exists() {
        let _ = fs::remove_dir_all(&final_dir);
    }
    if let Err(error) = retry_transient_backup_io(|| fs::rename(&temp_dir, &final_dir)) {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(SyncError::Io(error.to_string()));
    }
    Ok(BackupInfo {
        dir: final_dir,
        items,
        bytes: total_bytes,
        created_ms: now_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_identity_is_idempotent_and_atomic() {
        let tmp = tempfile::tempdir().unwrap();
        let first = DeviceIdentity::load_or_create(tmp.path(), "alice-laptop").unwrap();
        assert!(first.id.starts_with("dev_"));
        assert_eq!(first.id.len(), 4 + 26);
        assert_eq!(first.name, "alice-laptop");
        assert_eq!(first.v, DEVICE_IDENTITY_VERSION);
        let second = DeviceIdentity::load_or_create(tmp.path(), "ignored").unwrap();
        assert_eq!(first, second);
        // 配置目录外无副作用，设备文件位于 sync/device.json。
        assert!(tmp.path().join("sync").join("device.json").is_file());
        // 写入后没有残留临时文件。
        let leftovers: Vec<_> = fs::read_dir(tmp.path().join("sync"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn state_tolerates_unknown_fields_and_retains_extra() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = SyncPaths::for_library(tmp.path(), "lib_alice");
        paths.ensure_dirs().unwrap();
        let raw = r#"{"v":1,"library_id":"lib_alice","sync_videos":true,"future_field":{"x":1}}"#;
        fs::write(paths.state_path(), raw).unwrap();
        let state = paths.load_state().unwrap();
        assert_eq!(state.library_id, "lib_alice");
        assert!(state.sync_enabled, "缺省应默认开启同步");
        assert!(state.sync_scope.videos);
        assert!(state.sync_scope.images);
        assert!(state.sync_scope.clips);
        assert_eq!(state.sync_start, crate::sync::scope::SyncStartState::Started);
        assert_eq!(state.extra.get("future_field"), Some(&serde_json::json!({"x": 1})));
        paths.save_state(&state).unwrap();
        let reloaded = paths.load_state().unwrap();
        assert_eq!(reloaded.extra.get("future_field"), Some(&serde_json::json!({"x": 1})));
        // 新建默认状态视频同步关闭，且显式开始门默认关闭（fail-closed）。
        assert!(!LibrarySyncState::new("lib_b").sync_scope.videos);
    }

    #[test]
    fn log_and_history_are_bounded() {
        let mut state = LibrarySyncState::new("lib_a");
        for i in 0..60 {
            state.push_log(SyncLogEntry {
                at_ms: i,
                summary: format!("s{i}"),
                ..Default::default()
            });
        }
        assert_eq!(state.log.len(), MAX_SYNC_LOG_ENTRIES);
        assert_eq!(state.log.first().unwrap().at_ms, 10);
        assert_eq!(state.log.last().unwrap().at_ms, 59);

        let now = 1_000_000_000_i64;
        let old = now - VERSION_HISTORY_RETENTION_DAYS as i64 * 86_400_000 - 1;
        state.record_history(
            HistoryEntry {
                commit: "old".into(),
                time_ms: old,
                ..Default::default()
            },
            now,
        );
        state.record_history(
            HistoryEntry {
                commit: "a".into(),
                time_ms: now - 10,
                ..Default::default()
            },
            now,
        );
        state.record_history(
            HistoryEntry {
                commit: "b".into(),
                time_ms: now,
                ..Default::default()
            },
            now,
        );
        assert_eq!(state.history.len(), 2);
        assert_eq!(state.history[0].commit, "b");
        assert_eq!(state.history[1].commit, "a");
    }

    #[test]
    fn backup_retry_returns_non_transient_errors_immediately() {
        let calls = std::cell::Cell::new(0);
        let result: std::io::Result<()> = retry_transient_backup_io(|| {
            calls.set(calls.get() + 1);
            Err(std::io::Error::from_raw_os_error(2))
        });
        assert_eq!(result.unwrap_err().raw_os_error(), Some(2));
        assert_eq!(calls.get(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn backup_retry_recovers_from_injected_access_and_sharing_errors() {
        use std::cell::Cell;
        for code in [5, 32, 33] {
            let calls = Cell::new(0);
            let result: std::io::Result<()> = retry_transient_backup_io(|| {
                calls.set(calls.get() + 1);
                if calls.get() <= 2 {
                    Err(std::io::Error::from_raw_os_error(code))
                } else {
                    Ok(())
                }
            });
            assert!(result.is_ok(), "os error {code} 应在重试后成功");
            assert_eq!(calls.get(), 3);
        }
        // 持续占用时重试有界退出并保留原始错误，不无限循环。
        let attempts = Cell::new(0);
        let exhausted = retry_transient_backup_io(|| -> std::io::Result<()> {
            attempts.set(attempts.get() + 1);
            Err(std::io::Error::from_raw_os_error(5))
        });
        assert_eq!(exhausted.unwrap_err().raw_os_error(), Some(5));
        assert_eq!(attempts.get(), BACKUP_IO_RETRY_DELAYS_MS.len() + 1);
    }

    #[cfg(windows)]
    #[test]
    fn first_backup_retries_transient_exclusive_file_lock() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let paths = SyncPaths::for_library(tmp.path().join("config"), "lib_alice");
        fs::create_dir_all(root.join(".fullfold")).unwrap();
        fs::write(
            root.join(".fullfold").join("library.json"),
            br#"{"schema_version":1,"id":"lib_alice","name":"Alice"}"#,
        )
        .unwrap();
        let item_dir = root.join("2026").join("2026-12").join("cap_1");
        fs::create_dir_all(&item_dir).unwrap();
        fs::write(item_dir.join("item.json"), br#"{"id":"cap_1"}"#).unwrap();

        // 可控注入：以 share_mode(0) 独占打开 item.json，备份读取将得到 Windows
        // 瞬态占用错误（5/32）；释放句柄后备份必须靠有界重试成功。
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(item_dir.join("item.json"))
            .unwrap();
        let root_clone = root.clone();
        let paths_clone = paths.clone();
        let handle = std::thread::spawn(move || {
            create_first_backup(&root_clone, &paths_clone, 1_700_000_000_000)
        });
        std::thread::sleep(Duration::from_millis(80));
        drop(lock);
        let backup = handle
            .join()
            .unwrap()
            .expect("瞬时占用释放后首次备份应重试成功");
        assert_eq!(backup.items, 1);
        assert!(backup.dir.join("manifest.json").is_file());
    }
}
