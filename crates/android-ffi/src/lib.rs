//! Fullfold Android 只读同步协议 FFI（UniFFI）。
//!
//! 复用 `fullfold-core::sync::{protocol,catalog}` 的对象模型与哈希校验，只做 GET 读取：
//! - `path` 模式：`head.json → commit(m/<sha>) → tree(t/<sha>) → item.json / 原始媒体(o/<sha>)`；
//! - `worker_v1` 模式：自部署 Worker 的 `GET /v1/head`、`GET /v1/library`、`GET /v1/catalog`
//!   与 `GET /v1/objects/<kind>/<sha>`，每个受保护请求带 `Authorization: Bearer <qm_>`；
//!   无/损坏 catalog 时降级走 worker 的 head→commit→tree 旧目录路径。
//!
//! 不调用 `SyncEngine::sync_once` 或 `build_remote_snapshot`，不扫描本机图库，不发起任何
//! 写入/上传/删除请求（除 `pair_mobile` 的一次性 `POST /v1/mobile/pair`）；媒体/预览经哈希
//! 校验后先落临时文件再原子改名到调用方给定的应用私有目录，FFI 只回传路径与小元数据。
//!
//! 线程模型：core 侧为同步阻塞 `ureq`，Kotlin 必须在后台线程调用；一个
//! [`ReadSession`] 串行执行（内部 `Mutex` 保证并发=1），每请求受 `timeout_ms` 约束，
//! `cancel()` 可在任意线程调用并置位取消标记；所有请求前、响应后与落盘前都会检查，
//! 已取消的任务一律丢弃结果且不提交文件。

use std::fmt;
use std::fs;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use fullfold_core::sync::catalog::{
    is_valid_catalog_id, parse_catalog_manifest, parse_catalog_shard, CatalogItem, CatalogManifest,
    CatalogShard, CATALOG_MAX_SAFE_INTEGER, CATALOG_SHARD_MAX_BYTES,
};
use fullfold_core::sync::protocol::{
    chunk_plan, is_valid_sha256_hex, verify_object, verify_object_for_key, Commit, FileIndex, Head,
    ObjectKey, ProtocolError, Tree, TreeEntry, CHUNK_SIZE_BYTES, MAX_FILE_BYTES,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

uniffi::setup_scaffolding!();

/// 单对象读取上限（防御性上限，避免恶意/异常远端撑爆手机内存）。
const MAX_SPIKE_OBJECT_BYTES: u64 = 64 * 1024 * 1024;
/// `item.json` 读取上限。
const MAX_ITEM_JSON_BYTES: u64 = 4 * 1024 * 1024;
/// 条目正文 `files/content.md` 读取上限。
const MAX_CONTENT_MD_BYTES: u64 = 8 * 1024 * 1024;
/// `head` 读取上限。
const MAX_HEAD_BYTES: u64 = 4 * 1024 * 1024;
/// `/v1/library`、`/v1/head` 等小型 JSON 响应上限。
const MAX_SMALL_JSON_BYTES: u64 = 1024 * 1024;
/// `/v1/catalog` 响应上限（manifest 最多 4096 分片引用，远小于此值）。
const MAX_CATALOG_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;
/// 配对响应上限。
const MAX_PAIR_RESPONSE_BYTES: u64 = 64 * 1024;
/// 错误响应体读取上限（仅用于提取安全错误码，绝不整体回显）。
const MAX_ERROR_BODY_BYTES: u64 = 16 * 1024;
/// 预览对象上限（32 MiB，与 catalog 预览引用一致）。
const MAX_PREVIEW_BYTES: u64 = CATALOG_SHARD_MAX_BYTES as u64;
/// 目录页大小硬上限（有界页大小；并发恒为 1）。
const MAX_PAGE_SIZE: u32 = 20;
/// 请求超时允许范围（毫秒）。
const MIN_TIMEOUT_MS: u32 = 50;
const MAX_TIMEOUT_MS: u32 = 120_000;
/// 配对 label 最大长度（与 Worker 契约一致，按 UTF-16 码元计）。
const MAX_PAIR_LABEL_UNITS: usize = 64;
/// 请求风格常量。
const API_STYLE_PATH: &str = "path";
const API_STYLE_WORKER_V1: &str = "worker_v1";
/// `fetch_mobile_catalog` 返回模式。
const MODE_CATALOG: &str = "catalog";
const MODE_TREE_FALLBACK: &str = "tree_fallback";

/// FFI 错误（映射到 Kotlin 密封类 `FfiError`）。
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    /// 本次读取已被 `ReadSession.cancel()` 取消，结果已丢弃且未落盘。
    #[error("读取已取消，结果已丢弃")]
    Cancelled,
    /// 等待远端响应超时；未提交任何结果。
    #[error("读取超时")]
    TimedOut,
    /// 配置非法（base_url / prefix / timeout_ms / api_style / auth_token / item_id / dest_dir 等）。
    #[error("配置非法：{detail}")]
    InvalidConfig { detail: String },
    /// 网络或服务端错误（连接失败、5xx、限流、401/403 等）。
    #[error("网络错误：{detail}")]
    Network { detail: String },
    /// 协议对象非法、哈希不一致、字段越界或配对凭据无效/过期/已用。
    #[error("协议错误：{detail}")]
    Protocol { detail: String },
    /// 远端缺少请求的对象（HTTP 404）、条目不存在或旧 Worker 不支持该路由。
    #[error("对象缺失：{detail}")]
    NotFound { detail: String },
    /// 本机文件读写失败。
    #[error("读写失败：{detail}")]
    Io { detail: String },
}

impl From<ProtocolError> for FfiError {
    fn from(error: ProtocolError) -> Self {
        Self::Protocol {
            detail: error.to_string(),
        }
    }
}

/// 只读连接配置。
#[derive(Clone, uniffi::Record)]
pub struct ReadConfig {
    /// 服务根地址（仅 http/https，例如模拟器上的 `http://10.0.2.2:8787`）。
    pub base_url: String,
    /// 同步 prefix（`path` 模式下相对根的对象路径前缀，例如 `sync`；可为空）。
    pub prefix: String,
    /// 单个 HTTP 请求超时（毫秒，50–120000）。
    pub timeout_ms: u32,
    /// 手机只读凭据 `qm_...`（`worker_v1` 必填；仅通过 `Authorization: Bearer` 发送）。
    pub auth_token: Option<String>,
    /// 请求风格：`"path"`（旧测试服务/S3/WebDAV 前缀路径）或 `"worker_v1"`（自部署 Worker 路由）。
    pub api_style: String,
}

impl fmt::Debug for ReadConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadConfig")
            .field("base_url", &self.base_url)
            .field("prefix", &self.prefix)
            .field("timeout_ms", &self.timeout_ms)
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "<redacted>"),
            )
            .field("api_style", &self.api_style)
            .finish()
    }
}

/// 手机配对成功结果（`POST /v1/mobile/pair` 201）。
#[derive(Clone, uniffi::Record)]
pub struct MobilePairResult {
    /// 手机只读凭据明文 `qm_...`；调用方应存入系统安全存储，禁止日志/URL。
    pub token: String,
    /// 凭据标识 `mt_...`（不可用于认证）。
    pub token_id: String,
    /// 固定为 `read`。
    pub scope: String,
    /// Worker 服务端签发的库 ID。
    pub library_id: String,
    /// 创建时间（Unix 毫秒）。
    pub created_at_ms: i64,
}

impl fmt::Debug for MobilePairResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MobilePairResult")
            .field("token", &"<redacted>")
            .field("token_id", &self.token_id)
            .field("scope", &self.scope)
            .field("library_id", &self.library_id)
            .field("created_at_ms", &self.created_at_ms)
            .finish()
    }
}

/// 已校验头部摘要。
#[derive(Debug, Clone, uniffi::Record)]
pub struct HeadSummary {
    pub seq: u64,
    pub commit_sha: String,
    pub head_id: String,
    pub updated_ms: i64,
    pub device: String,
}

/// 目录页中的一条只读条目摘要（由已校验的 `item.json` 解析）。
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemSummary {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub source_url: Option<String>,
    /// `item.json` 在树中的相对路径。
    pub item_path: String,
    /// `item.json` 原始字节的 SHA-256（已按对象键校验）。
    pub item_sha256: String,
    pub item_bytes: u64,
    /// 恒为真：摘要只来自哈希校验通过的 `item.json`。
    pub verified: bool,
}

/// 一次目录读取结果：绑定到已校验的 commit/tree。
#[derive(Debug, Clone, uniffi::Record)]
pub struct CatalogPage {
    pub head: HeadSummary,
    pub commit_sha: String,
    pub tree_sha: String,
    /// 树内全部文件条目数。
    pub entries_total: u32,
    /// 树内 `item.json` 条目总数。
    pub items_total: u32,
    pub offset: u32,
    /// 实际生效的页大小（≤ 20）。
    pub page_size: u32,
    pub items: Vec<ItemSummary>,
    /// 本会话累计 HTTP 请求数。
    pub requests: u32,
    /// 本次调用耗时（毫秒）。
    pub elapsed_ms: u64,
}

/// catalog 条目预览引用 `{sha256, bytes, w, h, format}`。
#[derive(Debug, Clone, uniffi::Record)]
pub struct MobilePreview {
    pub sha256: String,
    pub bytes: i64,
    pub w: u32,
    pub h: u32,
    pub format: String,
}

/// catalog 条目（完整字段，来自已校验的 `catalog` 分片）。
#[derive(Debug, Clone, uniffi::Record)]
pub struct MobileCatalogItem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub folders: Vec<String>,
    pub tags: Vec<String>,
    pub status: String,
    pub deleted: bool,
    pub added_at_ms: i64,
    pub updated_at_ms: i64,
    pub bytes: i64,
    pub sha256: Option<String>,
    pub content_sha256: Option<String>,
    pub preview: Option<MobilePreview>,
}

/// 一页移动目录：`worker_v1` 走 catalog 或降级旧树路径；`path` 模式走旧树路径。
#[derive(Debug, Clone, uniffi::Record)]
pub struct MobileCatalogPage {
    /// `"catalog"`（manifest+分片）或 `"tree_fallback"`（旧 head→commit→tree 目录）。
    pub mode: String,
    /// 连接/清单绑定的 library_id；降级且旧 Worker 无 `/v1/library` 时为 None。
    pub library_id: Option<String>,
    pub offset: u32,
    /// 实际生效的页大小（≤ 20）。
    pub page_size: u32,
    /// 目录条目总数（catalog 模式取 manifest.item_count；降级模式取树内 item 总数）。
    pub items_total: u32,
    /// catalog 模式下的条目页；降级模式下为空。
    pub items: Vec<MobileCatalogItem>,
    /// 降级模式下的旧目录页（head/commit/tree/item.json 摘要）；catalog 模式下为 None。
    pub tree_page: Option<CatalogPage>,
    /// 本会话累计 HTTP 请求数。
    pub requests: u32,
    /// 本次调用耗时（毫秒）。
    pub elapsed_ms: u64,
}

/// 条目目录内 `files/` 下的一个文件（来自已校验 tree）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileItemFile {
    /// 相对条目目录的路径，如 `files/content.md`、`files/inline/a.png`。
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

/// 单条目正文与文件清单（来自已校验的 tree/item.json/content.md）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileItemContent {
    pub item_id: String,
    pub title: String,
    pub kind: String,
    pub content_md: String,
    pub content_sha256: String,
    pub content_bytes: u64,
    /// 该条目目录下 tree 中全部 `files/` 条目（不含 `item.json`，可含 `files/content.md`）。
    pub files: Vec<MobileItemFile>,
}

/// 已校验并落盘的媒体/预览文件描述。
#[derive(Debug, Clone, uniffi::Record)]
pub struct MediaFile {
    pub item_id: String,
    /// 应用私有目录内的最终文件绝对路径。
    pub path: String,
    /// 整文件 SHA-256（与树条目及 `item.json` 一致，已校验）。
    pub sha256: String,
    pub bytes: u64,
    pub mime: String,
    pub verified: bool,
    pub requests: u32,
    pub elapsed_ms: u64,
}

struct BoundSnapshot {
    head: Head,
    commit: Commit,
    tree: Tree,
}

struct CatalogState {
    library_id: String,
    manifest: CatalogManifest,
    /// 按需加载的分片缓存，下标与 `manifest.shards` 一一对应。
    shards: Vec<Option<CatalogShard>>,
}

enum MobileCatalogState {
    Fallback { library_id: Option<String> },
    Ready(Box<CatalogState>),
}

struct SessionState {
    bound: Option<BoundSnapshot>,
    catalog: Option<MobileCatalogState>,
}

struct RawResponse {
    status: u16,
    bytes: Vec<u8>,
}

/// 只读会话：串行执行 GET、哈希校验与小元数据解析。
#[derive(uniffi::Object)]
pub struct ReadSession {
    config: ReadConfig,
    agent: ureq::Agent,
    cancelled: AtomicBool,
    requests: AtomicU32,
    state: Mutex<SessionState>,
}

#[uniffi::export]
impl ReadSession {
    /// 创建会话；配置校验失败立刻返回 [`FfiError::InvalidConfig`]。
    #[uniffi::constructor]
    pub fn new(config: ReadConfig) -> Result<Arc<Self>, FfiError> {
        let base_url = normalize_base_url(&config.base_url)?;
        let prefix = normalize_prefix(&config.prefix)?;
        let timeout_ms = validate_timeout(config.timeout_ms)?;
        let api_style = normalize_api_style(&config.api_style)?;
        let auth_token = match config.auth_token {
            Some(token) => {
                if !is_valid_auth_token(&token) {
                    return Err(FfiError::InvalidConfig {
                        detail: "auth_token 格式非法".to_string(),
                    });
                }
                Some(token)
            }
            None => None,
        };
        if api_style == API_STYLE_WORKER_V1 && auth_token.is_none() {
            return Err(FfiError::InvalidConfig {
                detail: "worker_v1 需要 auth_token".to_string(),
            });
        }
        let timeout = Duration::from_millis(u64::from(timeout_ms));
        let agent = ureq::AgentBuilder::new()
            .timeout(timeout)
            .timeout_connect(timeout)
            .redirects(0)
            .build();
        Ok(Arc::new(Self {
            config: ReadConfig {
                base_url,
                prefix,
                timeout_ms,
                auth_token,
                api_style,
            },
            agent,
            cancelled: AtomicBool::new(false),
            requests: AtomicU32::new(0),
            state: Mutex::new(SessionState {
                bound: None,
                catalog: None,
            }),
        }))
    }

    /// 置位取消标记（可在任意线程调用，不阻塞）；在途请求返回后结果会被丢弃。
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// 读取并校验 `head → commit → tree`（首次调用时绑定快照），
    /// 再按页读取并校验该页条目的 `item.json`（串行、页大小 ≤ 20）。
    pub fn fetch_catalog(&self, offset: u32, page_size: u32) -> Result<CatalogPage, FfiError> {
        let started = Instant::now();
        let page_size = validate_page_size(page_size)?;
        let mut state = self.lock_state();
        self.tree_catalog_page(&mut state, offset, page_size, started)
    }

    /// 移动端目录读取：
    /// - `worker_v1`：`GET /v1/library` → `GET /v1/catalog`，按需拉取并校验分片后分页返回
    ///   `mode="catalog"`；无 catalog、旧 Worker 或清单损坏时自动降级为 `head→commit→tree`
    ///   旧目录路径并返回 `mode="tree_fallback"`（`tree_page` 携带旧目录页摘要）。
    /// - `path`：走旧树路径并返回 `mode="tree_fallback"`。
    pub fn fetch_mobile_catalog(
        &self,
        offset: u32,
        page_size: u32,
    ) -> Result<MobileCatalogPage, FfiError> {
        let started = Instant::now();
        let page_size = validate_page_size(page_size)?;
        let mut state = self.lock_state();
        if !self.is_worker() {
            let page = self.tree_catalog_page(&mut state, offset, page_size, started)?;
            return Ok(MobileCatalogPage {
                mode: MODE_TREE_FALLBACK.to_string(),
                library_id: None,
                offset,
                page_size,
                items_total: page.items_total,
                items: Vec::new(),
                tree_page: Some(page),
                requests: self.requests.load(Ordering::Relaxed),
                elapsed_ms: elapsed_ms(started),
            });
        }
        self.ensure_worker_catalog(&mut state)?;
        let fallback = match state.catalog.as_ref() {
            Some(MobileCatalogState::Fallback { library_id }) => Some(library_id.clone()),
            _ => None,
        };
        if let Some(library_id) = fallback {
            let page = self.tree_catalog_page(&mut state, offset, page_size, started)?;
            return Ok(MobileCatalogPage {
                mode: MODE_TREE_FALLBACK.to_string(),
                library_id,
                offset,
                page_size,
                items_total: page.items_total,
                items: Vec::new(),
                tree_page: Some(page),
                requests: self.requests.load(Ordering::Relaxed),
                elapsed_ms: elapsed_ms(started),
            });
        }
        let Some(MobileCatalogState::Ready(catalog)) = state.catalog.as_mut() else {
            return Err(FfiError::Protocol {
                detail: "catalog 状态异常".to_string(),
            });
        };
        let items_total = u32::try_from(catalog.manifest.item_count).unwrap_or(u32::MAX);
        let library_id = catalog.library_id.clone();
        let want = page_size as usize;
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let end = start.saturating_add(want);
        let mut items = Vec::with_capacity(want);
        let mut index: usize = 0;
        let mut loaded_all = true;
        let shard_count = catalog.manifest.shards.len();
        for shard_index in 0..shard_count {
            if index >= end {
                loaded_all = false;
                break;
            }
            if catalog.shards[shard_index].is_none() {
                let (shard_sha, shard_bytes) = {
                    let shard_ref = &catalog.manifest.shards[shard_index];
                    (shard_ref.sha256.clone(), shard_ref.bytes)
                };
                let expected = u64::try_from(shard_bytes).map_err(|_| FfiError::Protocol {
                    detail: format!("catalog 分片 {shard_index} bytes 非法"),
                })?;
                let key = ObjectKey::Blob(shard_sha.clone());
                key.validate()?;
                let bytes = self.get_object(&key.relative_path(), expected)?;
                if bytes.len() as u64 != expected {
                    return Err(FfiError::Protocol {
                        detail: format!(
                            "catalog 分片 {shard_index} 长度 {} 与 manifest 声明 {expected} 不一致",
                            bytes.len()
                        ),
                    });
                }
                verify_object(&bytes, &shard_sha)?;
                let shard = parse_catalog_shard(&bytes, Some(&catalog.library_id))?;
                catalog.shards[shard_index] = Some(shard);
            }
            if shard_index > 0 {
                if let (Some(prev), Some(current)) = (
                    catalog.shards[shard_index - 1].as_ref(),
                    catalog.shards[shard_index].as_ref(),
                ) {
                    if let (Some(prev_last), Some(current_first)) =
                        (prev.items.last(), current.items.first())
                    {
                        if prev_last.id.as_bytes() >= current_first.id.as_bytes() {
                            return Err(FfiError::Protocol {
                                detail: format!(
                                    "catalog 分片 {shard_index} 首条 id 未严格大于上一分片末条"
                                ),
                            });
                        }
                    }
                }
            }
            let shard = catalog.shards[shard_index]
                .as_ref()
                .expect("分片已在上方加载");
            for item in &shard.items {
                if index >= start && items.len() < want {
                    items.push(to_mobile_item(item));
                }
                index += 1;
            }
        }
        if loaded_all && i64::try_from(index).ok() != Some(catalog.manifest.item_count) {
            return Err(FfiError::Protocol {
                detail: format!(
                    "catalog 分片条目总数 {index} 与 manifest item_count {} 不一致",
                    catalog.manifest.item_count
                ),
            });
        }
        Ok(MobileCatalogPage {
            mode: MODE_CATALOG.to_string(),
            library_id: Some(library_id),
            offset,
            page_size,
            items_total,
            items,
            tree_page: None,
            requests: self.requests.load(Ordering::Relaxed),
            elapsed_ms: elapsed_ms(started),
        })
    }

    /// 按条读取原始媒体：校验 `item.json` 声明的 `sha256`/`bytes` 与树条目一致
    /// 及对象字节哈希后，写入 `dest_dir/<item_id>.<ext>`（先临时文件再原子改名）。
    /// 取消发生在落盘前时不留下任何文件。
    pub fn fetch_media(&self, item_id: String, dest_dir: String) -> Result<MediaFile, FfiError> {
        let started = Instant::now();
        validate_item_id(&item_id)?;
        if dest_dir.trim().is_empty() {
            return Err(FfiError::InvalidConfig {
                detail: "dest_dir 不能为空".to_string(),
            });
        }
        let mut state = self.lock_state();
        self.ensure_bound(&mut state)?;
        let snapshot = state.bound.as_ref().expect("ensure_bound 已填充快照");

        let item_entry = find_item_entry(&snapshot.tree, &item_id)?;
        let item_bytes = self.download_entry(&snapshot.tree, item_entry, MAX_ITEM_JSON_BYTES)?;
        let item = parse_item_summary(item_entry, &item_bytes)?;
        let (expected_sha, expected_bytes, ext) = item_media_contract(item_entry, &item_bytes)?;
        let media_entry = snapshot
            .tree
            .entries
            .iter()
            .find(|entry| {
                entry.path
                    == format!(
                        "{}/files/original.{ext}",
                        item_dir_of(&item_entry.path).unwrap_or("")
                    )
            })
            .ok_or_else(|| FfiError::NotFound {
                detail: format!("树中不存在条目 {item_id} 的原始文件 files/original.{ext}"),
            })?;
        if media_entry.sha != expected_sha || media_entry.size != expected_bytes {
            return Err(FfiError::Protocol {
                detail: format!(
                    "树条目 {} 与 item.json 声明的 sha256/bytes 不一致",
                    media_entry.path
                ),
            });
        }
        let bytes = self.download_entry(&snapshot.tree, media_entry, MAX_SPIKE_OBJECT_BYTES)?;
        if bytes.len() as u64 != expected_bytes {
            return Err(FfiError::Protocol {
                detail: format!(
                    "媒体 {} 字节数 {} 与 item.json 声明 {} 不一致",
                    media_entry.path,
                    bytes.len(),
                    expected_bytes
                ),
            });
        }
        verify_object(&bytes, &expected_sha)?;

        let dir = std::path::Path::new(&dest_dir);
        fs::create_dir_all(dir).map_err(|error| FfiError::Io {
            detail: format!("创建目录失败：{error}"),
        })?;
        let final_path = dir.join(format!("{}.{}", item.id, ext));
        let temp_path = dir.join(format!(".{}.{}.part", item.id, std::process::id()));
        self.check_cancel()?;
        fs::write(&temp_path, &bytes).map_err(|error| FfiError::Io {
            detail: format!("写入临时文件失败：{error}"),
        })?;
        if let Err(error) = self.check_cancel() {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        if let Err(error) = install_temp(&temp_path, &final_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        Ok(MediaFile {
            item_id: item.id,
            path: final_path.to_string_lossy().into_owned(),
            sha256: expected_sha,
            bytes: expected_bytes,
            mime: mime_for_ext(&ext).to_string(),
            verified: true,
            requests: self.requests.load(Ordering::Relaxed),
            elapsed_ms: elapsed_ms(started),
        })
    }

    /// 按需读取条目正文与文件清单：
    /// 复用当前会话已绑定（或按需绑定）的 `head → commit → tree`，按目录名定位
    /// `<itemDir>/item.json`（校验哈希/字节且 `id == item_id`）与
    /// `<itemDir>/files/content.md`（≤8 MiB，校验哈希/字节与 UTF-8），
    /// 返回标题、kind、Markdown 正文与该目录 `files/` 下的全部 tree 条目。
    /// 正文只经 FFI 返回内存字符串，不写盘。
    pub fn fetch_item_content(&self, item_id: String) -> Result<MobileItemContent, FfiError> {
        validate_item_id(&item_id)?;
        let mut state = self.lock_state();
        self.ensure_bound(&mut state)?;
        let snapshot = state.bound.as_ref().expect("ensure_bound 已填充快照");

        let item_entry = find_item_entry(&snapshot.tree, &item_id)?;
        let item_dir = item_dir_of(&item_entry.path).ok_or_else(|| FfiError::Protocol {
            detail: format!("非条目 item.json 路径：{}", item_entry.path),
        })?;
        let item_bytes = self.download_entry(&snapshot.tree, item_entry, MAX_ITEM_JSON_BYTES)?;
        let (title, kind) = parse_item_content_meta(item_entry, &item_bytes, &item_id)?;

        let content_path = format!("{item_dir}/files/content.md");
        let content_entry = snapshot
            .tree
            .entries
            .iter()
            .find(|entry| entry.path == content_path)
            .ok_or_else(|| FfiError::NotFound {
                detail: format!("树中不存在条目 {item_id} 的正文 {content_path}"),
            })?;
        let content_raw =
            self.download_entry(&snapshot.tree, content_entry, MAX_CONTENT_MD_BYTES)?;
        let content_md = String::from_utf8(content_raw).map_err(|_| FfiError::Protocol {
            detail: format!("正文 {content_path} 不是合法 UTF-8"),
        })?;

        let files_prefix = format!("{item_dir}/files/");
        let files = snapshot
            .tree
            .entries
            .iter()
            .filter_map(|entry| {
                let relative = entry.path.strip_prefix(&files_prefix)?;
                if relative.is_empty() {
                    return None;
                }
                Some(MobileItemFile {
                    path: format!("files/{relative}"),
                    sha256: entry.sha.clone(),
                    bytes: entry.size,
                })
            })
            .collect();

        Ok(MobileItemContent {
            item_id,
            title,
            kind,
            content_md,
            content_sha256: content_entry.sha.clone(),
            content_bytes: content_entry.size,
            files,
        })
    }

    /// 按条目相对路径读取并校验单个 `files/` 文件，原子落盘到
    /// `dest_dir/<item_id>/<relative_path>`（先同目录临时文件再改名）。
    /// `relative_path` 必须以 `files/` 开头且不含 `..`/绝对路径/反斜杠；
    /// 未在已校验 tree 中精确匹配返回 [`FfiError::NotFound`]；
    /// 校验失败或取消时不留下临时文件或目标文件。
    pub fn fetch_item_file(
        &self,
        item_id: String,
        relative_path: String,
        dest_dir: String,
    ) -> Result<MediaFile, FfiError> {
        let started = Instant::now();
        validate_item_id(&item_id)?;
        validate_item_relative_path(&relative_path)?;
        if dest_dir.trim().is_empty() {
            return Err(FfiError::InvalidConfig {
                detail: "dest_dir 不能为空".to_string(),
            });
        }
        let mut state = self.lock_state();
        self.ensure_bound(&mut state)?;
        let snapshot = state.bound.as_ref().expect("ensure_bound 已填充快照");

        let item_entry = find_item_entry(&snapshot.tree, &item_id)?;
        let item_dir = item_dir_of(&item_entry.path).ok_or_else(|| FfiError::Protocol {
            detail: format!("非条目 item.json 路径：{}", item_entry.path),
        })?;
        let tree_path = format!("{item_dir}/{relative_path}");
        let file_entry = snapshot
            .tree
            .entries
            .iter()
            .find(|entry| entry.path == tree_path)
            .ok_or_else(|| FfiError::NotFound {
                detail: format!("树中不存在条目 {item_id} 的文件 {relative_path}"),
            })?;
        let bytes = self.download_entry(&snapshot.tree, file_entry, MAX_SPIKE_OBJECT_BYTES)?;
        if bytes.len() as u64 != file_entry.size {
            return Err(FfiError::Protocol {
                detail: format!(
                    "条目文件 {relative_path} 字节数 {} 与树条目 {} 不一致",
                    bytes.len(),
                    file_entry.size
                ),
            });
        }
        verify_object(&bytes, &file_entry.sha)?;
        self.check_cancel()?;

        let item_dir_path = std::path::Path::new(&dest_dir).join(&item_id);
        let mut final_path = item_dir_path.clone();
        for segment in relative_path.split('/') {
            final_path.push(segment);
        }
        let parent = final_path.parent().unwrap_or(&item_dir_path);
        fs::create_dir_all(parent).map_err(|error| FfiError::Io {
            detail: format!("创建目录失败：{error}"),
        })?;
        let file_name = final_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file");
        let temp_path = parent.join(format!(".{file_name}.{}.part", std::process::id()));
        self.check_cancel()?;
        fs::write(&temp_path, &bytes).map_err(|error| FfiError::Io {
            detail: format!("写入临时文件失败：{error}"),
        })?;
        if let Err(error) = self.check_cancel() {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        if let Err(error) = install_temp(&temp_path, &final_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        Ok(MediaFile {
            item_id,
            path: final_path.to_string_lossy().into_owned(),
            sha256: file_entry.sha.clone(),
            bytes: file_entry.size,
            mime: mime_for_item_file(file_name, &bytes).to_string(),
            verified: true,
            requests: self.requests.load(Ordering::Relaxed),
            elapsed_ms: elapsed_ms(started),
        })
    }

    /// 按内容哈希读取并校验预览对象（`o/<sha>`），原子写 `dest_dir/preview_<sha>`。
    /// 哈希/长度不符或参数非法一律 [`FfiError::Protocol`]；失败时不留下任何文件。
    pub fn fetch_preview(
        &self,
        preview_sha256: String,
        expected_bytes: u64,
        dest_dir: String,
    ) -> Result<MediaFile, FfiError> {
        let started = Instant::now();
        if !is_valid_sha256_hex(&preview_sha256) {
            return Err(FfiError::Protocol {
                detail: "preview_sha256 必须是 64 位小写十六进制 SHA-256".to_string(),
            });
        }
        if expected_bytes == 0 || expected_bytes > MAX_PREVIEW_BYTES {
            return Err(FfiError::Protocol {
                detail: format!("预览 bytes 必须在 1..={MAX_PREVIEW_BYTES}，实际 {expected_bytes}"),
            });
        }
        if dest_dir.trim().is_empty() {
            return Err(FfiError::InvalidConfig {
                detail: "dest_dir 不能为空".to_string(),
            });
        }
        let _state = self.lock_state();
        self.check_cancel()?;
        let key = ObjectKey::Blob(preview_sha256.clone());
        key.validate()?;
        let bytes = self.get_object(&key.relative_path(), expected_bytes)?;
        if bytes.len() as u64 != expected_bytes {
            return Err(FfiError::Protocol {
                detail: format!(
                    "预览对象长度 {} 与期望 {expected_bytes} 不一致",
                    bytes.len()
                ),
            });
        }
        verify_object(&bytes, &preview_sha256)?;
        self.check_cancel()?;

        let dir = std::path::Path::new(&dest_dir);
        fs::create_dir_all(dir).map_err(|error| FfiError::Io {
            detail: format!("创建目录失败：{error}"),
        })?;
        let file_name = format!("preview_{preview_sha256}");
        let final_path = dir.join(&file_name);
        let temp_path = dir.join(format!(".{file_name}.{}.part", std::process::id()));
        self.check_cancel()?;
        fs::write(&temp_path, &bytes).map_err(|error| FfiError::Io {
            detail: format!("写入临时文件失败：{error}"),
        })?;
        if let Err(error) = self.check_cancel() {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        if let Err(error) = install_temp(&temp_path, &final_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        Ok(MediaFile {
            item_id: file_name,
            path: final_path.to_string_lossy().into_owned(),
            sha256: preview_sha256,
            bytes: expected_bytes,
            mime: sniff_mime(&bytes).to_string(),
            verified: true,
            requests: self.requests.load(Ordering::Relaxed),
            elapsed_ms: elapsed_ms(started),
        })
    }
}

/// 手机配对：`POST <base_url>/v1/mobile/pair`（无 Bearer）→ 201 返回 `qm_` 只读凭据。
/// 错误详情只含稳定错误码，绝不包含 token 或原始响应体。
#[uniffi::export]
pub fn pair_mobile(
    base_url: String,
    code: String,
    label: Option<String>,
    timeout_ms: u32,
) -> Result<MobilePairResult, FfiError> {
    let base_url = normalize_base_url(&base_url)?;
    let timeout_ms = validate_timeout(timeout_ms)?;
    if code.is_empty() || code.len() > 512 || code.chars().any(char::is_control) {
        return Err(FfiError::InvalidConfig {
            detail: "code 非法".to_string(),
        });
    }
    if let Some(label) = &label {
        if label.encode_utf16().count() > MAX_PAIR_LABEL_UNITS
            || label.chars().any(char::is_control)
        {
            return Err(FfiError::InvalidConfig {
                detail: format!("label 必须不超过 {MAX_PAIR_LABEL_UNITS} 个字符且不含控制字符"),
            });
        }
    }
    #[derive(Serialize)]
    struct PairRequest<'a> {
        code: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<&'a str>,
    }
    let body = serde_json::to_string(&PairRequest {
        code: &code,
        label: label.as_deref(),
    })
    .map_err(|_| FfiError::InvalidConfig {
        detail: "配对请求序列化失败".to_string(),
    })?;
    let timeout = Duration::from_millis(u64::from(timeout_ms));
    let agent = ureq::AgentBuilder::new()
        .timeout(timeout)
        .timeout_connect(timeout)
        .redirects(0)
        .build();
    let url = format!("{base_url}/v1/mobile/pair");
    let started = Instant::now();
    let response = match agent
        .post(&url)
        .set("Content-Type", "application/json")
        .send_string(&body)
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let error_code = read_error_code(response);
            return Err(map_pair_error(status, error_code.as_deref()));
        }
        Err(error @ ureq::Error::Transport(_)) => {
            if is_timeout_error(&error, started.elapsed(), timeout) {
                return Err(FfiError::TimedOut);
            }
            return Err(FfiError::Network {
                detail: format!("配对请求失败：{error}"),
            });
        }
    };
    let status = response.status();
    if status != 201 {
        return Err(FfiError::Protocol {
            detail: format!("配对响应状态非法（HTTP {status}）"),
        });
    }
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_PAIR_RESPONSE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| {
            let text = error.to_string();
            if error.kind() == std::io::ErrorKind::TimedOut || text.contains("timed out") {
                FfiError::TimedOut
            } else {
                FfiError::Network {
                    detail: format!("读取配对响应失败：{error}"),
                }
            }
        })?;
    if bytes.len() as u64 > MAX_PAIR_RESPONSE_BYTES {
        return Err(FfiError::Protocol {
            detail: "配对响应超过大小上限".to_string(),
        });
    }
    parse_pair_response(&bytes)
}

impl ReadSession {
    fn is_worker(&self) -> bool {
        self.config.api_style == API_STYLE_WORKER_V1
    }

    fn lock_state(&self) -> MutexGuard<'_, SessionState> {
        self.state.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn check_cancel(&self) -> Result<(), FfiError> {
        if self.cancelled.load(Ordering::SeqCst) {
            Err(FfiError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn worker_token(&self) -> Result<&str, FfiError> {
        match self.config.auth_token.as_deref() {
            Some(token) if is_valid_auth_token(token) => Ok(token),
            _ => Err(FfiError::InvalidConfig {
                detail: "worker_v1 缺少 auth_token".to_string(),
            }),
        }
    }

    fn path_url(&self, rel: &str) -> String {
        if self.config.prefix.is_empty() {
            format!("{}/{}", self.config.base_url, rel)
        } else {
            format!("{}/{}/{}", self.config.base_url, self.config.prefix, rel)
        }
    }

    fn worker_url(&self, path: &str) -> String {
        format!("{}{}", self.config.base_url, path)
    }

    /// 首次调用绑定并校验 head/commit/tree；之后复用同一已校验提交。
    fn ensure_bound(&self, state: &mut SessionState) -> Result<(), FfiError> {
        if state.bound.is_some() {
            return self.check_cancel();
        }
        self.check_cancel()?;
        let head = if self.is_worker() {
            let response = self.worker_get_status("/v1/head", MAX_HEAD_BYTES)?;
            if response.status != 200 {
                return Err(FfiError::NotFound {
                    detail: format!(
                        "远端没有可用 head（/v1/head 返回 HTTP {}）",
                        response.status
                    ),
                });
            }
            parse_head_response(&response.bytes)?
        } else {
            let head_bytes = self.get_path("head.json", MAX_HEAD_BYTES)?;
            Head::parse(&head_bytes)?
        };
        self.check_cancel()?;
        let commit_sha = head.commit.clone();
        let commit_key = ObjectKey::Commit(commit_sha.clone());
        commit_key.validate()?;
        let commit_bytes = self.get_object(&commit_key.relative_path(), 8 * 1024 * 1024)?;
        verify_object_for_key(&commit_key, &commit_bytes)?;
        let commit = Commit::parse(&commit_bytes)?;
        if commit.sha() != commit_sha {
            return Err(FfiError::Protocol {
                detail: "commit 对象不是规范 JSON 字节".to_string(),
            });
        }
        if commit.seq != head.seq {
            return Err(FfiError::Protocol {
                detail: format!(
                    "commit seq {} 与 head seq {} 不一致",
                    commit.seq, head.seq
                ),
            });
        }
        self.check_cancel()?;
        let tree_sha = commit.tree.clone();
        let tree_key = ObjectKey::Tree(tree_sha.clone());
        tree_key.validate()?;
        let tree_bytes = self.get_object(&tree_key.relative_path(), 16 * 1024 * 1024)?;
        verify_object_for_key(&tree_key, &tree_bytes)?;
        let tree = Tree::parse(&tree_bytes)?;
        if tree.sha() != tree_sha {
            return Err(FfiError::Protocol {
                detail: "tree 对象不是规范 JSON 字节".to_string(),
            });
        }
        state.bound = Some(BoundSnapshot {
            head,
            commit,
            tree,
        });
        Ok(())
    }

    /// 旧树路径目录页：`head→commit→tree→item.json`（path 与 worker 降级共用）。
    fn tree_catalog_page(
        &self,
        state: &mut SessionState,
        offset: u32,
        page_size: u32,
        started: Instant,
    ) -> Result<CatalogPage, FfiError> {
        self.ensure_bound(state)?;
        let snapshot = state.bound.as_ref().expect("ensure_bound 已填充快照");

        let entries_total = u32::try_from(snapshot.tree.entries.len()).unwrap_or(u32::MAX);
        let item_entries: Vec<&TreeEntry> = snapshot
            .tree
            .entries
            .iter()
            .filter(|entry| item_dir_of(&entry.path).is_some())
            .collect();
        let items_total = u32::try_from(item_entries.len()).unwrap_or(u32::MAX);
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let end = start
            .saturating_add(page_size as usize)
            .min(item_entries.len());
        let mut items = Vec::with_capacity(end.saturating_sub(start));
        if start < end {
            for entry in &item_entries[start..end] {
                let bytes = self.download_entry(&snapshot.tree, entry, MAX_ITEM_JSON_BYTES)?;
                let item = parse_item_summary(entry, &bytes)?;
                items.push(item);
            }
        }
        let head = &snapshot.head;
        Ok(CatalogPage {
            head: HeadSummary {
                seq: head.seq,
                commit_sha: head.commit.clone(),
                head_id: head.head_id.clone(),
                updated_ms: head.updated_ms,
                device: head.device.clone(),
            },
            commit_sha: snapshot.commit.sha(),
            tree_sha: snapshot.tree.sha(),
            entries_total,
            items_total,
            offset,
            page_size,
            items,
            requests: self.requests.load(Ordering::Relaxed),
            elapsed_ms: elapsed_ms(started),
        })
    }

    /// worker_v1 的 catalog 发现与降级决策：成功缓存 manifest（分片懒加载），
    /// 无 catalog/旧 Worker/清单损坏时缓存 Fallback（后续调用直接走树路径）。
    fn ensure_worker_catalog(&self, state: &mut SessionState) -> Result<(), FfiError> {
        if state.catalog.is_some() {
            return self.check_cancel();
        }
        self.check_cancel()?;
        let library_resp = self.worker_get_status("/v1/library", MAX_SMALL_JSON_BYTES)?;
        self.check_cancel()?;
        let library_id = if library_resp.status == 200 {
            parse_library_response(&library_resp.bytes).ok()
        } else {
            None
        };
        let Some(library_id) = library_id else {
            state.catalog = Some(MobileCatalogState::Fallback { library_id: None });
            return Ok(());
        };
        let catalog_resp =
            self.worker_get_status("/v1/catalog", MAX_CATALOG_RESPONSE_BYTES)?;
        self.check_cancel()?;
        if catalog_resp.status != 200 {
            state.catalog = Some(MobileCatalogState::Fallback {
                library_id: Some(library_id),
            });
            return Ok(());
        }
        match parse_catalog_manifest_response(&catalog_resp.bytes, &library_id) {
            Ok(manifest) => {
                let shard_count = manifest.shards.len();
                state.catalog = Some(MobileCatalogState::Ready(Box::new(CatalogState {
                    library_id,
                    manifest,
                    shards: vec![None; shard_count],
                })));
            }
            Err(_) => {
                state.catalog = Some(MobileCatalogState::Fallback {
                    library_id: Some(library_id),
                });
            }
        }
        Ok(())
    }

    /// 按树条目下载并校验完整字节（大文件按 FileIndex + 顺序分块读取）。
    fn download_entry(
        &self,
        tree: &Tree,
        entry: &TreeEntry,
        max_bytes: u64,
    ) -> Result<Vec<u8>, FfiError> {
        if !tree.entries.iter().any(|candidate| candidate == entry) {
            return Err(FfiError::Protocol {
                detail: format!("树条目 {} 未在当前校验树内", entry.path),
            });
        }
        if entry.size > max_bytes {
            return Err(FfiError::Protocol {
                detail: format!(
                    "条目 {} 大小 {} 超过本次读取上限 {max_bytes}",
                    entry.path, entry.size
                ),
            });
        }
        if !entry.chunked {
            let key = ObjectKey::Blob(entry.sha.clone());
            key.validate()?;
            let bytes = self.get_object(&key.relative_path(), max_bytes)?;
            if bytes.len() as u64 != entry.size {
                return Err(FfiError::Protocol {
                    detail: format!(
                        "对象 {} 大小 {} 与树条目 {} 不一致",
                        key.relative_path(),
                        bytes.len(),
                        entry.size
                    ),
                });
            }
            verify_object_for_key(&key, &bytes)?;
            return Ok(bytes);
        }
        let index_key = ObjectKey::FileIndex(entry.sha.clone());
        index_key.validate()?;
        let index_bytes = self.get_object(&index_key.relative_path(), 4 * 1024 * 1024)?;
        verify_object_for_key(&index_key, &index_bytes)?;
        let index = FileIndex::parse(&index_bytes)?;
        if index.sha256 != entry.sha || index.size != entry.size {
            return Err(FfiError::Protocol {
                detail: format!("FileIndex 与树条目 {} 不一致", entry.path),
            });
        }
        let plan = chunk_plan(entry.size)?;
        if plan.chunk_sizes.len() != index.chunks.len()
            || plan
                .chunk_sizes
                .iter()
                .zip(&index.chunks)
                .any(|(expected, chunk)| *expected != chunk.size)
        {
            return Err(FfiError::Protocol {
                detail: format!("FileIndex 分块布局与条目 {} 大小不一致", entry.path),
            });
        }
        let mut out = Vec::with_capacity(
            usize::try_from(entry.size.min(64 * 1024 * 1024)).unwrap_or(0),
        );
        for chunk in &index.chunks {
            let key = ObjectKey::Chunk(chunk.sha.clone());
            key.validate()?;
            let bytes = self.get_object(&key.relative_path(), CHUNK_SIZE_BYTES)?;
            if bytes.len() as u64 != chunk.size {
                return Err(FfiError::Protocol {
                    detail: format!(
                        "分块 {} 大小 {} 与 FileIndex {} 不一致",
                        key.relative_path(),
                        bytes.len(),
                        chunk.size
                    ),
                });
            }
            verify_object_for_key(&key, &bytes)?;
            out.extend_from_slice(&bytes);
        }
        if out.len() as u64 != entry.size {
            return Err(FfiError::Protocol {
                detail: format!(
                    "条目 {} 总大小 {} 与树条目 {} 不一致",
                    entry.path,
                    out.len(),
                    entry.size
                ),
            });
        }
        verify_object_for_key(&ObjectKey::Blob(entry.sha.clone()), &out)?;
        Ok(out)
    }

    /// path 模式单次 GET（`<base>/<prefix>/<rel>`，无认证头）。
    fn get_path(&self, rel: &str, max_bytes: u64) -> Result<Vec<u8>, FfiError> {
        let url = self.path_url(rel);
        let response = self.http_get_raw(&url, None, max_bytes, &[200], rel)?;
        Ok(response.bytes)
    }

    /// 对象 GET：worker_v1 走 `/v1/objects/<rel>` 带 Bearer；path 走 `<prefix>/<rel>`。
    fn get_object(&self, rel: &str, max_bytes: u64) -> Result<Vec<u8>, FfiError> {
        if self.is_worker() {
            let token = self.worker_token()?;
            let path = format!("/v1/objects/{rel}");
            let url = self.worker_url(&path);
            let response = self.http_get_raw(&url, Some(token), max_bytes, &[200], rel)?;
            Ok(response.bytes)
        } else {
            self.get_path(rel, max_bytes)
        }
    }

    /// worker 路由 GET：带 `Authorization: Bearer <token>`，接受 200/404/405 由调用方判定降级。
    fn worker_get_status(&self, path: &str, max_bytes: u64) -> Result<RawResponse, FfiError> {
        let token = self.worker_token()?;
        let url = self.worker_url(path);
        self.http_get_raw(&url, Some(token), max_bytes, &[200, 404, 405], path)
    }

    /// 单次 GET：检查取消 → 受超时约束的请求（可选 Bearer）→ 有界读取 → 再检查取消。
    /// 错误文案只含受控路径/状态/白名单错误码，绝不包含 token 或响应体。
    fn http_get_raw(
        &self,
        url: &str,
        bearer: Option<&str>,
        max_bytes: u64,
        accepted: &[u16],
        what: &str,
    ) -> Result<RawResponse, FfiError> {
        self.check_cancel()?;
        let timeout = Duration::from_millis(u64::from(self.config.timeout_ms));
        self.requests.fetch_add(1, Ordering::Relaxed);
        let started = Instant::now();
        let mut request = self.agent.get(url);
        if let Some(token) = bearer {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                if accepted.contains(&status) {
                    return Ok(RawResponse {
                        status,
                        bytes: Vec::new(),
                    });
                }
                let error_code = read_error_code(response);
                return Err(map_http_status(status, error_code.as_deref(), what));
            }
            Err(error @ ureq::Error::Transport(_)) => {
                if is_timeout_error(&error, started.elapsed(), timeout) {
                    return Err(FfiError::TimedOut);
                }
                return Err(FfiError::Network {
                    detail: format!("请求 {what} 失败：{error}"),
                });
            }
        };
        self.check_cancel()?;
        let status = response.status();
        if !accepted.contains(&status) {
            let error_code = read_error_code(response);
            return Err(map_http_status(status, error_code.as_deref(), what));
        }
        let limit = max_bytes.min(MAX_SPIKE_OBJECT_BYTES);
        let bytes = read_success_body(response, limit, what)?;
        self.check_cancel()?;
        Ok(RawResponse { status, bytes })
    }
}

fn validate_timeout(timeout_ms: u32) -> Result<u32, FfiError> {
    if (MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout_ms) {
        Ok(timeout_ms)
    } else {
        Err(FfiError::InvalidConfig {
            detail: format!(
                "timeout_ms={timeout_ms} 超出范围 {MIN_TIMEOUT_MS}–{MAX_TIMEOUT_MS}"
            ),
        })
    }
}

fn validate_page_size(page_size: u32) -> Result<u32, FfiError> {
    if page_size == 0 {
        return Err(FfiError::InvalidConfig {
            detail: "page_size 必须 ≥ 1".to_string(),
        });
    }
    Ok(page_size.min(MAX_PAGE_SIZE))
}

fn normalize_api_style(raw: &str) -> Result<String, FfiError> {
    let trimmed = raw.trim();
    match trimmed {
        API_STYLE_PATH | API_STYLE_WORKER_V1 => Ok(trimmed.to_string()),
        _ => Err(FfiError::InvalidConfig {
            detail: format!("api_style 必须为 {API_STYLE_PATH} 或 {API_STYLE_WORKER_V1}：{raw}"),
        }),
    }
}

fn is_valid_auth_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 512
        && token.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

fn is_mobile_token_format(token: &str) -> bool {
    token.len() == 46
        && token.starts_with("qm_")
        && token.as_bytes()[3..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn is_mobile_token_id_format(token_id: &str) -> bool {
    token_id.len() == 25
        && token_id.starts_with("mt_")
        && token_id.as_bytes()[3..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn sanitize_error_code(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > 64 {
        return None;
    }
    if raw
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        Some(raw.to_string())
    } else {
        None
    }
}

/// 从错误响应体中仅提取并净化 `error.code`；原始响应体绝不进入错误文案。
fn read_error_code(response: ureq::Response) -> Option<String> {
    let mut bytes = Vec::new();
    let _ = response
        .into_reader()
        .take(MAX_ERROR_BODY_BYTES.saturating_add(1))
        .read_to_end(&mut bytes);
    if bytes.len() as u64 > MAX_ERROR_BODY_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let code = value.get("error")?.get("code")?.as_str()?;
    sanitize_error_code(code)
}

fn read_success_body(
    response: ureq::Response,
    limit: u64,
    what: &str,
) -> Result<Vec<u8>, FfiError> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| {
            let text = error.to_string();
            if error.kind() == std::io::ErrorKind::TimedOut || text.contains("timed out") {
                FfiError::TimedOut
            } else {
                FfiError::Network {
                    detail: format!("读取 {what} 响应失败：{error}"),
                }
            }
        })?;
    if bytes.len() as u64 > limit {
        return Err(FfiError::Protocol {
            detail: format!("对象 {what} 超过读取上限 {limit} 字节"),
        });
    }
    Ok(bytes)
}

fn map_http_status(status: u16, code: Option<&str>, what: &str) -> FfiError {
    let suffix = match code {
        Some(code) => format!(" {code}"),
        None => String::new(),
    };
    match status {
        404 => FfiError::NotFound {
            detail: format!("远端缺少 {what}（HTTP 404{suffix}）"),
        },
        401 | 403 => FfiError::Network {
            detail: format!("远端拒绝读取 {what}（HTTP {status}{suffix}）"),
        },
        other => FfiError::Network {
            detail: format!("远端返回 HTTP {other}{suffix}：{what}"),
        },
    }
}

fn map_pair_error(status: u16, code: Option<&str>) -> FfiError {
    match (status, code) {
        (401, Some("pair_expired")) => FfiError::Protocol {
            detail: "pair_expired: 配对短码已过期".to_string(),
        },
        (401, Some("pair_used")) => FfiError::Protocol {
            detail: "pair_used: 配对短码已被使用".to_string(),
        },
        (401, Some("pair_invalid")) => FfiError::Protocol {
            detail: "pair_invalid: 配对短码无效".to_string(),
        },
        (400, _) => FfiError::InvalidConfig {
            detail: "invalid_request: 配对请求参数非法".to_string(),
        },
        (429, _) => FfiError::Network {
            detail: "too_many_mobile_tokens: 手机只读凭据数量已达上限".to_string(),
        },
        (404 | 405, _) => FfiError::NotFound {
            detail: format!("旧版 Worker 不支持移动配对（HTTP {status}）"),
        },
        (401, _) => FfiError::Network {
            detail: "配对请求未通过认证（HTTP 401）".to_string(),
        },
        (503, _) => FfiError::Network {
            detail: "配对服务暂不可用（HTTP 503）".to_string(),
        },
        _ => FfiError::Network {
            detail: format!("配对请求失败（HTTP {status}）"),
        },
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPairResponse {
    token: String,
    token_id: String,
    scope: String,
    library_id: String,
    created_at_ms: i64,
}

fn parse_pair_response(bytes: &[u8]) -> Result<MobilePairResult, FfiError> {
    let raw: RawPairResponse = serde_json::from_slice(bytes).map_err(|_| FfiError::Protocol {
        detail: "配对响应解析失败".to_string(),
    })?;
    if !is_mobile_token_format(&raw.token) {
        return Err(FfiError::Protocol {
            detail: "配对响应 token 格式非法".to_string(),
        });
    }
    if !is_mobile_token_id_format(&raw.token_id) {
        return Err(FfiError::Protocol {
            detail: "配对响应 token_id 格式非法".to_string(),
        });
    }
    if raw.scope != "read" {
        return Err(FfiError::Protocol {
            detail: "配对响应 scope 非 read".to_string(),
        });
    }
    if !is_valid_catalog_id(&raw.library_id) {
        return Err(FfiError::Protocol {
            detail: "配对响应 library_id 非法".to_string(),
        });
    }
    if !(0..=CATALOG_MAX_SAFE_INTEGER).contains(&raw.created_at_ms) {
        return Err(FfiError::Protocol {
            detail: "配对响应 created_at_ms 越界".to_string(),
        });
    }
    Ok(MobilePairResult {
        token: raw.token,
        token_id: raw.token_id,
        scope: raw.scope,
        library_id: raw.library_id,
        created_at_ms: raw.created_at_ms,
    })
}

fn parse_head_response(bytes: &[u8]) -> Result<Head, FfiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| FfiError::Protocol {
        detail: "head 响应解析失败".to_string(),
    })?;
    let head = value.get("head").ok_or_else(|| FfiError::Protocol {
        detail: "head 响应缺少 head 字段".to_string(),
    })?;
    let head_bytes = serde_json::to_vec(head).map_err(|_| FfiError::Protocol {
        detail: "head 响应序列化失败".to_string(),
    })?;
    Ok(Head::parse(&head_bytes)?)
}

fn parse_library_response(bytes: &[u8]) -> Result<String, FfiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| FfiError::Protocol {
        detail: "/v1/library 响应解析失败".to_string(),
    })?;
    let id = value
        .get("library_id")
        .and_then(Value::as_str)
        .ok_or_else(|| FfiError::Protocol {
            detail: "/v1/library 缺少 library_id".to_string(),
        })?;
    if !is_valid_catalog_id(id) {
        return Err(FfiError::Protocol {
            detail: "/v1/library 的 library_id 非法".to_string(),
        });
    }
    Ok(id.to_string())
}

fn parse_catalog_manifest_response(
    bytes: &[u8],
    library_id: &str,
) -> Result<CatalogManifest, FfiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| FfiError::Protocol {
        detail: "/v1/catalog 响应解析失败".to_string(),
    })?;
    let manifest = value.get("manifest").ok_or_else(|| FfiError::Protocol {
        detail: "/v1/catalog 响应缺少 manifest".to_string(),
    })?;
    let manifest_bytes = serde_json::to_vec(manifest).map_err(|_| FfiError::Protocol {
        detail: "/v1/catalog manifest 序列化失败".to_string(),
    })?;
    Ok(parse_catalog_manifest(&manifest_bytes, Some(library_id))?)
}

fn to_mobile_item(item: &CatalogItem) -> MobileCatalogItem {
    MobileCatalogItem {
        id: item.id.clone(),
        kind: item.kind.as_str().to_string(),
        title: item.title.clone(),
        folders: item.folders.clone(),
        tags: item.tags.clone(),
        status: item.status.as_str().to_string(),
        deleted: item.deleted,
        added_at_ms: item.added_at_ms,
        updated_at_ms: item.updated_at_ms,
        bytes: item.bytes,
        sha256: item.sha256.clone(),
        content_sha256: item.content_sha256.clone(),
        preview: item.preview.as_ref().map(|preview| MobilePreview {
            sha256: preview.sha256.clone(),
            bytes: preview.bytes,
            w: preview.w,
            h: preview.h,
            format: preview.format.as_str().to_string(),
        }),
    }
}

fn is_timeout_error(
    error: &ureq::Error,
    elapsed: Duration,
    timeout: Duration,
) -> bool {
    let ureq::Error::Transport(transport) = error else {
        return false;
    };
    let message = transport.message().unwrap_or_default().to_ascii_lowercase();
    if message.contains("timed out") || message.contains("timeout") {
        return true;
    }
    if let Some(source) = std::error::Error::source(transport) {
        if let Some(io) = source.downcast_ref::<std::io::Error>() {
            if io.kind() == std::io::ErrorKind::TimedOut {
                return true;
            }
        }
    }
    elapsed + Duration::from_millis(25) >= timeout
}

fn normalize_base_url(raw: &str) -> Result<String, FfiError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(FfiError::InvalidConfig {
            detail: "base_url 必须以 http:// 或 https:// 开头".to_string(),
        });
    }
    let host = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(FfiError::InvalidConfig {
            detail: "base_url 主机部分非法".to_string(),
        });
    }
    Ok(trimmed.to_string())
}

fn normalize_prefix(raw: &str) -> Result<String, FfiError> {
    let mut parts = Vec::new();
    for part in raw.trim().split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(FfiError::InvalidConfig {
                    detail: "prefix 不允许包含 ..".to_string(),
                });
            }
            other => {
                if !other
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                {
                    return Err(FfiError::InvalidConfig {
                        detail: format!("prefix 段非法：{other}"),
                    });
                }
                parts.push(other);
            }
        }
    }
    Ok(parts.join("/"))
}

fn validate_item_id(item_id: &str) -> Result<(), FfiError> {
    let valid = !item_id.is_empty()
        && item_id.len() <= 64
        && item_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(FfiError::InvalidConfig {
            detail: format!("item_id 非法：{item_id}"),
        })
    }
}

/// 由已校验 tree 定位目录名等于 `item_id` 的 `item.json` 条目。
fn find_item_entry<'a>(tree: &'a Tree, item_id: &str) -> Result<&'a TreeEntry, FfiError> {
    tree.entries
        .iter()
        .find(|entry| {
            item_dir_of(&entry.path)
                .and_then(|dir| dir.rsplit('/').next())
                .is_some_and(|id| id == item_id)
        })
        .ok_or_else(|| FfiError::NotFound {
            detail: format!("树中不存在条目 {item_id} 的 item.json"),
        })
}

/// 校验 `fetch_item_file` 的相对路径：必须以 `files/` 开头，无 `..`/`.`/空段/
/// 绝对路径/反斜杠/冒号/控制字符，防止越出目标目录。
fn validate_item_relative_path(relative_path: &str) -> Result<(), FfiError> {
    let reject = |reason: &str| {
        Err(FfiError::InvalidConfig {
            detail: format!("relative_path 非法（{reason}）：{relative_path}"),
        })
    };
    if relative_path.is_empty() || relative_path.len() > 1024 {
        return reject("长度越界");
    }
    if !relative_path.starts_with("files/") {
        return reject("必须以 files/ 开头");
    }
    if relative_path.ends_with('/')
        || relative_path.contains('\\')
        || relative_path.contains('\0')
        || relative_path.contains(':')
        || relative_path.chars().any(char::is_control)
    {
        return reject("包含非法字符");
    }
    for segment in relative_path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return reject("路径段非法");
        }
    }
    Ok(())
}

/// 由 `YYYY/YYYY-MM/<id>/item.json` 返回条目目录；其它路径返回 `None`。
fn item_dir_of(path: &str) -> Option<&str> {
    let dir = path.strip_suffix("/item.json")?;
    let last = dir.rsplit('/').next()?;
    if last.is_empty() || last == "files" {
        None
    } else {
        Some(dir)
    }
}

#[derive(Deserialize)]
struct RawItem {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    source_url: Option<String>,
}

fn parse_item_summary(entry: &TreeEntry, bytes: &[u8]) -> Result<ItemSummary, FfiError> {
    let dir = item_dir_of(&entry.path).ok_or_else(|| FfiError::Protocol {
        detail: format!("非条目 item.json 路径：{}", entry.path),
    })?;
    let dir_id = dir.rsplit('/').next().unwrap_or_default();
    let raw: RawItem = serde_json::from_slice(bytes).map_err(|error| FfiError::Protocol {
        detail: format!("item.json 解析失败（{}）：{error}", entry.path),
    })?;
    if raw.id != dir_id {
        return Err(FfiError::Protocol {
            detail: format!("item.json id {} 与目录 {} 不一致", raw.id, dir_id),
        });
    }
    if raw.title.trim().is_empty() {
        return Err(FfiError::Protocol {
            detail: format!("item.json 缺少标题：{}", entry.path),
        });
    }
    if !is_valid_sha256_hex(&entry.sha) {
        return Err(FfiError::Protocol {
            detail: format!("树条目哈希非法：{}", entry.path),
        });
    }
    Ok(ItemSummary {
        id: raw.id,
        title: raw.title,
        kind: if raw.kind.is_empty() {
            "unknown".to_string()
        } else {
            raw.kind
        },
        source_url: raw.source_url,
        item_path: entry.path.clone(),
        item_sha256: entry.sha.clone(),
        item_bytes: entry.size,
        verified: true,
    })
}

#[derive(Deserialize)]
struct RawItemContentMeta {
    id: String,
    title: String,
    kind: String,
}

fn parse_item_content_meta(
    entry: &TreeEntry,
    bytes: &[u8],
    item_id: &str,
) -> Result<(String, String), FfiError> {
    let dir = item_dir_of(&entry.path).ok_or_else(|| FfiError::Protocol {
        detail: format!("非条目 item.json 路径：{}", entry.path),
    })?;
    let dir_id = dir.rsplit('/').next().unwrap_or_default();
    let raw: RawItemContentMeta =
        serde_json::from_slice(bytes).map_err(|error| FfiError::Protocol {
            detail: format!("item.json 解析失败（{}）：{error}", entry.path),
        })?;
    if raw.id != dir_id || raw.id != item_id {
        return Err(FfiError::Protocol {
            detail: format!(
                "item.json id {} 与请求 {} / 目录 {} 不一致",
                raw.id, item_id, dir_id
            ),
        });
    }
    if raw.title.trim().is_empty() {
        return Err(FfiError::Protocol {
            detail: format!("item.json 缺少标题：{}", entry.path),
        });
    }
    if raw.kind.trim().is_empty() {
        return Err(FfiError::Protocol {
            detail: format!("item.json 缺少 kind：{}", entry.path),
        });
    }
    Ok((raw.title, raw.kind))
}

#[derive(Deserialize)]
struct RawItemMedia {
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    ext: Option<String>,
}

fn item_media_contract(entry: &TreeEntry, bytes: &[u8]) -> Result<(String, u64, String), FfiError> {
    let raw: RawItemMedia = serde_json::from_slice(bytes).map_err(|error| FfiError::Protocol {
        detail: format!("item.json 媒体字段解析失败（{}）：{error}", entry.path),
    })?;
    let sha = raw.sha256.ok_or_else(|| FfiError::Protocol {
        detail: format!("item.json 缺少 sha256：{}", entry.path),
    })?;
    if !is_valid_sha256_hex(&sha) {
        return Err(FfiError::Protocol {
            detail: format!("item.json sha256 非法：{sha}"),
        });
    }
    let size = raw.bytes.ok_or_else(|| FfiError::Protocol {
        detail: format!("item.json 缺少 bytes：{}", entry.path),
    })?;
    if size > MAX_FILE_BYTES || size > MAX_SPIKE_OBJECT_BYTES {
        return Err(FfiError::Protocol {
            detail: format!("item.json 声明的媒体大小越界：{size}"),
        });
    }
    let ext = raw.ext.unwrap_or_default().to_ascii_lowercase();
    let valid_ext = !ext.is_empty()
        && ext.len() <= 8
        && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if !valid_ext {
        return Err(FfiError::Protocol {
            detail: format!("item.json ext 非法：{ext}"),
        });
    }
    Ok((sha, size, ext))
}

fn mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}

/// 条目文件（非原始媒体）的 MIME：优先按扩展名，未知扩展名回退魔数嗅探。
fn mime_for_item_file(file_name: &str, bytes: &[u8]) -> &'static str {
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "md" => "text/markdown",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "txt" => "text/plain",
        _ => sniff_mime(bytes),
    }
}

fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

fn install_temp(temp: &std::path::Path, dest: &std::path::Path) -> Result<(), FfiError> {
    match fs::rename(temp, dest) {
        Ok(()) => Ok(()),
        Err(first) => {
            if dest.exists() {
                let _ = fs::remove_file(dest);
                if fs::rename(temp, dest).is_ok() {
                    return Ok(());
                }
            }
            Err(FfiError::Io {
                detail: format!("落盘重命名失败（{first}）：{}", dest.display()),
            })
        }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
