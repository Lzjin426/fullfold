//! Fullfold Android 只读同步协议 FFI（UniFFI spike）。
//!
//! 复用 `fullfold-core::sync::protocol` 的对象模型与哈希校验，只做 GET 读取：
//! `head.json → commit(m/<sha>) → tree(t/<sha>) → item.json / 原始媒体(o/<sha>)`。
//! 不调用 `SyncEngine::sync_once` 或 `build_remote_snapshot`，不扫描本机图库，
//! 不发起任何写入/上传/删除请求；媒体经哈希校验后先落临时文件再原子改名到调用方
//! 给定的应用私有目录，FFI 只回传路径与小元数据。
//!
//! 线程模型：core 侧为同步阻塞 `ureq`，Kotlin 必须在后台线程调用；一个
//! [`ReadSession`] 串行执行（内部 `Mutex` 保证并发=1），每请求受 `timeout_ms` 约束，
//! `cancel()` 可在任意线程调用并置位取消标记；所有请求前、响应后与落盘前都会检查，
//! 已取消的任务一律丢弃结果且不提交文件。

use std::fs;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use fullfold_core::sync::protocol::{
    chunk_plan, is_valid_sha256_hex, verify_object, verify_object_for_key, Commit, FileIndex, Head,
    ObjectKey, ProtocolError, Tree, TreeEntry, CHUNK_SIZE_BYTES, MAX_FILE_BYTES,
};
use serde::Deserialize;

uniffi::setup_scaffolding!();

/// 单对象读取上限（spike 防御性上限，避免恶意/异常远端撑爆手机内存）。
const MAX_SPIKE_OBJECT_BYTES: u64 = 64 * 1024 * 1024;
/// `item.json` 读取上限。
const MAX_ITEM_JSON_BYTES: u64 = 4 * 1024 * 1024;
/// 目录页大小硬上限（有界页大小；并发恒为 1）。
const MAX_PAGE_SIZE: u32 = 20;
/// 请求超时允许范围（毫秒）。
const MIN_TIMEOUT_MS: u32 = 50;
const MAX_TIMEOUT_MS: u32 = 120_000;

/// FFI 错误（映射到 Kotlin 密封类 `FfiError`）。
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    /// 本次读取已被 `ReadSession.cancel()` 取消，结果已丢弃且未落盘。
    #[error("读取已取消，结果已丢弃")]
    Cancelled,
    /// 等待远端响应超时；未提交任何结果。
    #[error("读取超时")]
    TimedOut,
    /// 配置非法（base_url / prefix / timeout_ms / item_id / dest_dir）。
    #[error("配置非法：{detail}")]
    InvalidConfig { detail: String },
    /// 网络或服务端错误（连接失败、5xx、限流等）。
    #[error("网络错误：{detail}")]
    Network { detail: String },
    /// 协议对象非法、哈希不一致或字段越界。
    #[error("协议错误：{detail}")]
    Protocol { detail: String },
    /// 远端缺少请求的对象（HTTP 404）或条目不存在。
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
#[derive(Debug, Clone, uniffi::Record)]
pub struct ReadConfig {
    /// 服务根地址（仅 http/https，例如模拟器上的 `http://10.0.2.2:8787`）。
    pub base_url: String,
    /// 同步 prefix（相对根的对象路径前缀，例如 `sync`；可为空）。
    pub prefix: String,
    /// 单个 HTTP 请求超时（毫秒，50–120000）。
    pub timeout_ms: u32,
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

/// 已校验并落盘的媒体文件描述。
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

/// 只读会话：绑定一个已校验提交，串行执行 GET 与小元数据解析。
#[derive(uniffi::Object)]
pub struct ReadSession {
    config: ReadConfig,
    agent: ureq::Agent,
    cancelled: AtomicBool,
    requests: AtomicU32,
    bound: Mutex<Option<BoundSnapshot>>,
}

#[uniffi::export]
impl ReadSession {
    /// 创建会话；配置校验失败立刻返回 [`FfiError::InvalidConfig`]。
    #[uniffi::constructor]
    pub fn new(config: ReadConfig) -> Result<Arc<Self>, FfiError> {
        let base_url = normalize_base_url(&config.base_url)?;
        let prefix = normalize_prefix(&config.prefix)?;
        if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&config.timeout_ms) {
            return Err(FfiError::InvalidConfig {
                detail: format!(
                    "timeout_ms={} 超出范围 {MIN_TIMEOUT_MS}–{MAX_TIMEOUT_MS}",
                    config.timeout_ms
                ),
            });
        }
        let timeout = std::time::Duration::from_millis(u64::from(config.timeout_ms));
        let agent = ureq::AgentBuilder::new()
            .timeout(timeout)
            .timeout_connect(timeout)
            .redirects(0)
            .build();
        Ok(Arc::new(Self {
            config: ReadConfig {
                base_url,
                prefix,
                timeout_ms: config.timeout_ms,
            },
            agent,
            cancelled: AtomicBool::new(false),
            requests: AtomicU32::new(0),
            bound: Mutex::new(None),
        }))
    }

    /// 置位取消标记（可在任意线程调用，不阻塞）；在途请求返回后结果会被丢弃。
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// 读取并校验 `head.json → commit → tree`（首次调用时绑定快照），
    /// 再按页读取并校验该页条目的 `item.json`（串行、页大小 ≤ 20）。
    pub fn fetch_catalog(&self, offset: u32, page_size: u32) -> Result<CatalogPage, FfiError> {
        let started = Instant::now();
        if page_size == 0 {
            return Err(FfiError::InvalidConfig {
                detail: "page_size 必须 ≥ 1".to_string(),
            });
        }
        let page_size = page_size.min(MAX_PAGE_SIZE);
        let mut guard = self.lock_bound();
        self.ensure_bound(&mut guard)?;
        let snapshot = guard.as_ref().expect("ensure_bound 已填充快照");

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
        let mut guard = self.lock_bound();
        self.ensure_bound(&mut guard)?;
        let snapshot = guard.as_ref().expect("ensure_bound 已填充快照");

        let item_entry = snapshot
            .tree
            .entries
            .iter()
            .find(|entry| {
                item_dir_of(&entry.path)
                    .and_then(|dir| dir.rsplit('/').next())
                    .is_some_and(|id| id == item_id)
            })
            .ok_or_else(|| FfiError::NotFound {
                detail: format!("树中不存在条目 {item_id} 的 item.json"),
            })?;
        let item_bytes = self.download_entry(&snapshot.tree, item_entry, MAX_ITEM_JSON_BYTES)?;
        let item = parse_item_summary(item_entry, &item_bytes)?;
        let (expected_sha, expected_bytes, ext) = item_media_contract(item_entry, &item_bytes)?;
        let media_entry = snapshot
            .tree
            .entries
            .iter()
            .find(|entry| entry.path == format!("{}/files/original.{ext}", item_dir_of(&item_entry.path).unwrap_or("")))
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
}

impl ReadSession {
    fn lock_bound(&self) -> MutexGuard<'_, Option<BoundSnapshot>> {
        self.bound.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn check_cancel(&self) -> Result<(), FfiError> {
        if self.cancelled.load(Ordering::SeqCst) {
            Err(FfiError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// 首次调用绑定并校验 head/commit/tree；之后复用同一已校验提交。
    fn ensure_bound(&self, slot: &mut Option<BoundSnapshot>) -> Result<(), FfiError> {
        if slot.is_some() {
            return self.check_cancel();
        }
        self.check_cancel()?;
        let head_bytes = self.http_get("head.json", 4 * 1024 * 1024)?;
        let head = Head::parse(&head_bytes)?;
        let commit_sha = head.commit.clone();
        let commit_bytes = self.http_get(&format!("m/{commit_sha}"), 8 * 1024 * 1024)?;
        let commit_key = ObjectKey::Commit(commit_sha.clone());
        commit_key.validate()?;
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
        let tree_sha = commit.tree.clone();
        let tree_bytes = self.http_get(&format!("t/{tree_sha}"), 16 * 1024 * 1024)?;
        let tree_key = ObjectKey::Tree(tree_sha.clone());
        tree_key.validate()?;
        verify_object_for_key(&tree_key, &tree_bytes)?;
        let tree = Tree::parse(&tree_bytes)?;
        if tree.sha() != tree_sha {
            return Err(FfiError::Protocol {
                detail: "tree 对象不是规范 JSON 字节".to_string(),
            });
        }
        *slot = Some(BoundSnapshot {
            head,
            commit,
            tree,
        });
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
            let bytes = self.http_get(&key.relative_path(), max_bytes)?;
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
        let index_bytes = self.http_get(&index_key.relative_path(), 4 * 1024 * 1024)?;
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
        let mut out = Vec::with_capacity(usize::try_from(entry.size.min(64 * 1024 * 1024)).unwrap_or(0));
        for chunk in &index.chunks {
            let key = ObjectKey::Chunk(chunk.sha.clone());
            key.validate()?;
            let bytes = self.http_get(&key.relative_path(), CHUNK_SIZE_BYTES)?;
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

    /// 单次 GET：检查取消 → 受超时约束的请求 → 有界读取 → 再检查取消。
    fn http_get(&self, rel: &str, max_bytes: u64) -> Result<Vec<u8>, FfiError> {
        self.check_cancel()?;
        let url = self.object_url(rel);
        let timeout = std::time::Duration::from_millis(u64::from(self.config.timeout_ms));
        self.requests.fetch_add(1, Ordering::Relaxed);
        let started = Instant::now();
        let response = match self.agent.get(&url).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(status, _)) => {
                return Err(match status {
                    404 => FfiError::NotFound {
                        detail: format!("远端缺少对象 {rel}（HTTP 404）"),
                    },
                    401 | 403 => FfiError::Network {
                        detail: format!("远端拒绝读取 {rel}（HTTP {status}）"),
                    },
                    other => FfiError::Network {
                        detail: format!("远端返回 HTTP {other}：{rel}"),
                    },
                });
            }
            Err(error @ ureq::Error::Transport(_)) => {
                if is_timeout_error(&error, started.elapsed(), timeout) {
                    return Err(FfiError::TimedOut);
                }
                return Err(FfiError::Network {
                    detail: format!("请求 {rel} 失败：{error}"),
                });
            }
        };
        self.check_cancel()?;
        let limit = max_bytes.min(MAX_SPIKE_OBJECT_BYTES);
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
                        detail: format!("读取 {rel} 响应失败：{error}"),
                    }
                }
            })?;
        if bytes.len() as u64 > limit {
            return Err(FfiError::Protocol {
                detail: format!("对象 {rel} 超过读取上限 {limit} 字节"),
            });
        }
        self.check_cancel()?;
        Ok(bytes)
    }

    fn object_url(&self, rel: &str) -> String {
        if self.config.prefix.is_empty() {
            format!("{}/{}", self.config.base_url, rel)
        } else {
            format!("{}/{}/{}", self.config.base_url, self.config.prefix, rel)
        }
    }
}

fn is_timeout_error(error: &ureq::Error, elapsed: std::time::Duration, timeout: std::time::Duration) -> bool {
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
    elapsed + std::time::Duration::from_millis(25) >= timeout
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
            detail: format!(
                "item.json id {} 与目录 {} 不一致",
                raw.id, dir_id
            ),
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
    let ext = raw
        .ext
        .unwrap_or_default()
        .to_ascii_lowercase();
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
