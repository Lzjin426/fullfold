//! 云同步协议对象模型（v0.1.10 M1 冻结契约）。
//!
//! 对象全部不可变、按内容寻址：原始字节对象（blob / chunk）的 id 是原始字节的
//! SHA-256，tree / commit 的 id 是规范 JSON 字节的 SHA-256；大文件清单
//! `FileIndex` 以整文件 SHA-256 作为对象键（`i/<文件 sha256>`，与树条目对齐，
//! 接收方可直接按条目定位清单），其内部 `sha256` 字段必须等于键哈希。规范 JSON
//! 固定为 `serde_json::to_vec` 紧凑输出，字段顺序由结构体定义决定，禁止让
//! `HashMap` 的迭代顺序进入规范字节。
//!
//! 本模块只处理「对象长什么样、怎么序列化、怎么校验」；同步范围、元数据筛选与
//! 合并策略留给后续 M1b。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::sync_manifest::sha256_file_streaming;

/// 同步协议标识（写入/校验握手与日志）。
pub const SYNC_PROTOCOL: &str = "fullfold-sync/1";
/// 协议代际；不兼容变更时递增。
pub const PROTOCOL_VERSION: u32 = 1;
/// 对象 schema 版本；所有 `{v: …}` 字段固定为它。
pub const OBJECT_VERSION: u32 = 1;
/// Commit 的 `format` 字段版本。
pub const COMMIT_FORMAT_VERSION: u32 = 1;
/// Commit 的 `app` 字段固定值。
pub const COMMIT_APP: &str = "fullfold/0.1.10";

/// 文件超过该字节数时改用分块上传（32 MiB）。
pub const CHUNK_THRESHOLD_BYTES: u64 = 32 * 1024 * 1024;
/// 分块大小（8 MiB；尾块可小于该值）。
pub const CHUNK_SIZE_BYTES: u64 = 8 * 1024 * 1024;
/// 单个文件允许的最大字节数（1 GiB）。
pub const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
/// 单批上传建议的原始字节上限（32 MiB，供引擎分批）。
pub const MAX_UPLOAD_BATCH_BYTES: u64 = CHUNK_THRESHOLD_BYTES;
/// 单批上传建议的对象数量上限（供引擎分批）。
pub const MAX_UPLOAD_OBJECTS: usize = 64;
/// 可变头部对象的文件名（固定在远端 prefix 根下）。
pub const HEAD_FILE_NAME: &str = "head.json";
/// FileIndex 的 `kind` 固定值。
pub const FILE_INDEX_KIND: &str = "chunked";
/// Commit 的 `enc` 固定值（M1 仅支持明文对象）。
pub const COMMIT_ENC_NONE: &str = "none";

/// 同步协议层的错误；所有消息均为可直接展示的中文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    /// JSON 解析失败或字段类型不符。
    InvalidJson(String),
    /// 字段值不满足协议约束。
    InvalidField(String),
    /// 版本/格式不兼容。
    UnsupportedVersion {
        /// 不兼容的字段名。
        field: &'static str,
        /// 实际读到的值。
        found: u32,
        /// 当前支持的版本。
        expected: u32,
    },
    /// 协议标识不兼容（握手或配置里的 `protocol` 不是 [`SYNC_PROTOCOL`]）。
    UnsupportedProtocol(String),
    /// 不支持的枚举取值（例如编码方式）。
    UnsupportedValue {
        /// 字段名。
        field: &'static str,
        /// 实际取值。
        value: String,
    },
    /// 内容哈希与声明的 SHA-256 不一致。
    HashMismatch {
        /// 期望的哈希。
        expected: String,
        /// 实际计算出的哈希。
        actual: String,
    },
    /// SHA-256 十六进制字符串格式非法（要求 64 位小写十六进制）。
    InvalidSha256(String),
    /// 相对路径非法。
    InvalidPath(String),
    /// 文件或对象超过协议上限。
    TooLarge {
        /// 实际大小。
        size: u64,
        /// 允许上限。
        max: u64,
    },
    /// 文件系统读写失败。
    Io(String),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(message) => write!(f, "云端对象 JSON 非法：{message}"),
            Self::InvalidField(message) => write!(f, "云端对象字段非法：{message}"),
            Self::UnsupportedVersion {
                field,
                found,
                expected,
            } => write!(f, "不兼容的协议版本：{field}={found}，当前仅支持 {expected}"),
            Self::UnsupportedProtocol(value) => {
                write!(f, "不兼容的同步协议：{value}，当前仅支持 {SYNC_PROTOCOL}")
            }
            Self::UnsupportedValue { field, value } => {
                write!(f, "不支持的协议取值：{field}={value}")
            }
            Self::HashMismatch { expected, actual } => {
                write!(f, "对象哈希不一致：期望 {expected}，实际 {actual}")
            }
            Self::InvalidSha256(value) => write!(f, "SHA-256 格式非法：{value}"),
            Self::InvalidPath(path) => write!(f, "相对路径非法：{path}"),
            Self::TooLarge { size, max } => write!(f, "文件过大：{size} 字节，上限 {max} 字节"),
            Self::Io(message) => write!(f, "读写失败：{message}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<std::io::Error> for ProtocolError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// 校验握手/配置中的协议标识必须为 [`SYNC_PROTOCOL`]。
pub fn ensure_protocol(protocol: &str) -> Result<(), ProtocolError> {
    if protocol == SYNC_PROTOCOL {
        Ok(())
    } else {
        Err(ProtocolError::UnsupportedProtocol(protocol.to_string()))
    }
}

/// 判断字符串是否为 64 位小写十六进制 SHA-256。
pub fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn ensure_sha256(value: &str) -> Result<(), ProtocolError> {
    if is_valid_sha256_hex(value) {
        Ok(())
    } else {
        Err(ProtocolError::InvalidSha256(value.to_string()))
    }
}

/// 计算字节内容的 SHA-256 小写十六进制。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_lower(&hasher.finalize())
}

/// 流式计算文件 SHA-256 与字节数（复用 2 MiB 缓冲，禁止整文件读入内存）。
pub fn sha256_file(path: &Path) -> Result<(u64, String), ProtocolError> {
    sha256_file_streaming(path, 0).map_err(|error| ProtocolError::Io(format!("{path:?}: {error}")))
}

/// 校验对象字节与期望哈希一致。
pub fn verify_object(bytes: &[u8], expected_sha: &str) -> Result<(), ProtocolError> {
    ensure_sha256(expected_sha)?;
    let actual = sha256_hex(bytes);
    if actual == expected_sha {
        Ok(())
    } else {
        Err(ProtocolError::HashMismatch {
            expected: expected_sha.to_string(),
            actual,
        })
    }
}

/// 按对象键语义校验对象字节。
///
/// `Blob` / `Chunk` / `Tree` / `Commit` 仍要求内容哈希等于键内哈希；`FileIndex`
/// 以整文件 SHA-256 作为键（与树条目 `sha` 对齐，供接收方按 `i/<文件sha>` 直接
/// 定位清单），因此校验其规范 JSON、内部分块清单与 `sha256` 字段等于键内哈希。
pub fn verify_object_for_key(key: &ObjectKey, bytes: &[u8]) -> Result<(), ProtocolError> {
    match key {
        ObjectKey::FileIndex(expected) => {
            let index = FileIndex::parse(bytes)?;
            if index.canonical_bytes() != bytes {
                return Err(ProtocolError::InvalidField(
                    "FileIndex 必须使用规范 JSON 字节".to_string(),
                ));
            }
            if index.sha256 != *expected {
                return Err(ProtocolError::HashMismatch {
                    expected: expected.clone(),
                    actual: index.sha256,
                });
            }
            Ok(())
        }
        _ => verify_object(bytes, key.sha()),
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

fn json_bytes<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("协议对象序列化不会失败")
}

fn parse_json<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, ProtocolError> {
    serde_json::from_slice(bytes).map_err(|error| ProtocolError::InvalidJson(error.to_string()))
}

fn check_version(field: &'static str, found: u32, expected: u32) -> Result<(), ProtocolError> {
    if found == expected {
        Ok(())
    } else {
        Err(ProtocolError::UnsupportedVersion {
            field,
            found,
            expected,
        })
    }
}

/// 远端对象键（相对同步 prefix 的稳定路径）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", content = "sha")]
pub enum ObjectKey {
    /// 小文件原始字节：`o/<sha256>`。
    Blob(String),
    /// 大文件分块原始字节：`c/<sha256>`。
    Chunk(String),
    /// 大文件清单 JSON：`i/<整文件 sha256>`。
    FileIndex(String),
    /// 树对象 JSON：`t/<sha256>`。
    Tree(String),
    /// 提交对象 JSON：`m/<sha256>`。
    Commit(String),
}

impl ObjectKey {
    /// 相对远端 prefix 的稳定路径（不含前导 `/`）。
    pub fn relative_path(&self) -> String {
        let (prefix, sha) = match self {
            Self::Blob(sha) => ("o", sha),
            Self::Chunk(sha) => ("c", sha),
            Self::FileIndex(sha) => ("i", sha),
            Self::Tree(sha) => ("t", sha),
            Self::Commit(sha) => ("m", sha),
        };
        format!("{prefix}/{sha}")
    }

    /// 对象的内容哈希（即键里的 SHA-256）。
    pub fn sha(&self) -> &str {
        match self {
            Self::Blob(sha)
            | Self::Chunk(sha)
            | Self::FileIndex(sha)
            | Self::Tree(sha)
            | Self::Commit(sha) => sha,
        }
    }

    /// 校验键内哈希为 64 位小写十六进制。
    pub fn validate(&self) -> Result<(), ProtocolError> {
        ensure_sha256(self.sha())
    }

    /// 由相对路径解析对象键（`o/`、`c/`、`i/`、`t/`、`m/` 前缀）。
    pub fn parse_relative(relative: &str) -> Result<Self, ProtocolError> {
        let Some((prefix, sha)) = relative.split_once('/') else {
            return Err(ProtocolError::InvalidPath(relative.to_string()));
        };
        ensure_sha256(sha)?;
        let key = match prefix {
            "o" => Self::Blob(sha.to_string()),
            "c" => Self::Chunk(sha.to_string()),
            "i" => Self::FileIndex(sha.to_string()),
            "t" => Self::Tree(sha.to_string()),
            "m" => Self::Commit(sha.to_string()),
            _ => return Err(ProtocolError::InvalidPath(relative.to_string())),
        };
        Ok(key)
    }
}

/// 大文件分块计划。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkPlan {
    /// 文件总字节数。
    pub size: u64,
    /// 是否需要分块（`true` 时生成 FileIndex，否则单个 Blob）。
    pub chunked: bool,
    /// 单块字节数；Blob 模式为 0。
    pub chunk_size: u64,
    /// 每块（或整文件 Blob）的字节数列表。
    pub chunk_sizes: Vec<u64>,
}

impl ChunkPlan {
    /// 分块数量（Blob 模式恒为 1）。
    pub fn chunk_count(&self) -> usize {
        self.chunk_sizes.len()
    }
}

/// 计算文件分块计划；超过 [`MAX_FILE_BYTES`] 返回 [`ProtocolError::TooLarge`]。
pub fn chunk_plan(size: u64) -> Result<ChunkPlan, ProtocolError> {
    if size > MAX_FILE_BYTES {
        return Err(ProtocolError::TooLarge {
            size,
            max: MAX_FILE_BYTES,
        });
    }
    if size <= CHUNK_THRESHOLD_BYTES {
        return Ok(ChunkPlan {
            size,
            chunked: false,
            chunk_size: 0,
            chunk_sizes: vec![size],
        });
    }
    let mut chunk_sizes = Vec::new();
    let mut remaining = size;
    while remaining > 0 {
        let next = remaining.min(CHUNK_SIZE_BYTES);
        chunk_sizes.push(next);
        remaining -= next;
    }
    Ok(ChunkPlan {
        size,
        chunked: true,
        chunk_size: CHUNK_SIZE_BYTES,
        chunk_sizes,
    })
}

/// 单个分块的哈希与大小；也用于表示 Blob 模式下的整文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChunkSpec {
    /// 分块原始字节的 SHA-256（小写十六进制）。
    pub sha: String,
    /// 分块字节数。
    pub size: u64,
}

/// 大文件清单对象 `i/<sha256>`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIndex {
    /// schema 版本，固定为 [`OBJECT_VERSION`]。
    pub v: u32,
    /// 固定为 `"chunked"`。
    pub kind: String,
    /// 整文件流式 SHA-256（也是对象键里的 `<sha256>`）。
    pub sha256: String,
    /// 整文件字节数。
    pub size: u64,
    /// 分块字节数，固定为 [`CHUNK_SIZE_BYTES`]。
    pub chunk_size: u64,
    /// 按顺序排列的分块清单。
    pub chunks: Vec<ChunkSpec>,
}

impl FileIndex {
    /// 由整文件哈希与分块清单构造并校验。
    pub fn new(
        sha256: impl Into<String>,
        size: u64,
        chunks: Vec<ChunkSpec>,
    ) -> Result<Self, ProtocolError> {
        let index = Self {
            v: OBJECT_VERSION,
            kind: FILE_INDEX_KIND.to_string(),
            sha256: sha256.into(),
            size,
            chunk_size: CHUNK_SIZE_BYTES,
            chunks,
        };
        index.validate()?;
        Ok(index)
    }

    /// 规范 JSON 字节。
    pub fn canonical_bytes(&self) -> Vec<u8> {
        json_bytes(self)
    }

    /// 规范 JSON 字节的 SHA-256（即对象 id）。
    pub fn sha(&self) -> String {
        sha256_hex(&self.canonical_bytes())
    }

    /// 校验字段与协议约束。
    pub fn validate(&self) -> Result<(), ProtocolError> {
        check_version("v", self.v, OBJECT_VERSION)?;
        if self.kind != FILE_INDEX_KIND {
            return Err(ProtocolError::UnsupportedValue {
                field: "kind",
                value: self.kind.clone(),
            });
        }
        ensure_sha256(&self.sha256)?;
        if self.chunk_size != CHUNK_SIZE_BYTES {
            return Err(ProtocolError::InvalidField(format!(
                "chunk_size 必须为 {CHUNK_SIZE_BYTES}，实际 {}",
                self.chunk_size
            )));
        }
        if self.size > MAX_FILE_BYTES {
            return Err(ProtocolError::TooLarge {
                size: self.size,
                max: MAX_FILE_BYTES,
            });
        }
        if self.chunks.is_empty() {
            return Err(ProtocolError::InvalidField("chunks 不能为空".to_string()));
        }
        let mut total = 0u64;
        for (index, chunk) in self.chunks.iter().enumerate() {
            ensure_sha256(&chunk.sha)?;
            let is_last = index + 1 == self.chunks.len();
            if chunk.size == 0 || chunk.size > CHUNK_SIZE_BYTES {
                return Err(ProtocolError::InvalidField(format!(
                    "分块 {index} 大小非法：{}",
                    chunk.size
                )));
            }
            if !is_last && chunk.size != CHUNK_SIZE_BYTES {
                return Err(ProtocolError::InvalidField(format!(
                    "非尾块 {index} 必须为 {CHUNK_SIZE_BYTES} 字节"
                )));
            }
            total = total.checked_add(chunk.size).ok_or_else(|| {
                ProtocolError::InvalidField("分块总大小溢出".to_string())
            })?;
        }
        if total != self.size {
            return Err(ProtocolError::InvalidField(format!(
                "分块总大小 {total} 与 size {} 不一致",
                self.size
            )));
        }
        Ok(())
    }

    /// 解析并校验 FileIndex。
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let index: Self = parse_json(bytes)?;
        index.validate()?;
        Ok(index)
    }
}

/// 流式扫描文件的结果：整文件哈希、分块计划与各分块哈希。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedFile {
    /// 文件字节数。
    pub size: u64,
    /// 整文件 SHA-256。
    pub sha256: String,
    /// 分块计划。
    pub plan: ChunkPlan,
    /// 分块清单；Blob 模式下仅一项且 `sha` 等于整文件哈希。
    pub chunks: Vec<ChunkSpec>,
}

fn read_exact_or_io(reader: &mut File, buf: &mut [u8], context: &str) -> Result<(), ProtocolError> {
    reader
        .read_exact(buf)
        .map_err(|error| ProtocolError::Io(format!("{context}: {error}")))
}

/// 流式扫描文件：按 [`chunk_plan`] 逐块读取并计算整文件与每块 SHA-256。
pub fn scan_file(path: &Path) -> Result<ScannedFile, ProtocolError> {
    let meta = std::fs::metadata(path)
        .map_err(|error| ProtocolError::Io(format!("{path:?}: {error}")))?;
    let plan = chunk_plan(meta.len())?;
    if !plan.chunked {
        let (size, sha256) = sha256_file(path)?;
        if size != plan.size {
            return Err(ProtocolError::InvalidField(format!(
                "文件大小在扫描期间变化：期望 {}，实际 {size}",
                plan.size
            )));
        }
        let chunks = vec![ChunkSpec {
            sha: sha256.clone(),
            size,
        }];
        return Ok(ScannedFile {
            size,
            sha256,
            plan,
            chunks,
        });
    }

    let mut file =
        File::open(path).map_err(|error| ProtocolError::Io(format!("{path:?}: {error}")))?;
    let mut whole = Sha256::new();
    let mut chunks = Vec::with_capacity(plan.chunk_sizes.len());
    let mut buffer = vec![0u8; CHUNK_SIZE_BYTES as usize];
    for expected in &plan.chunk_sizes {
        let slice = &mut buffer[..*expected as usize];
        read_exact_or_io(&mut file, slice, "读取分块")?;
        let chunk_sha = sha256_hex(slice);
        whole.update(slice);
        chunks.push(ChunkSpec {
            sha: chunk_sha,
            size: *expected,
        });
    }
    let mut extra = [0u8; 1];
    if file
        .read(&mut extra)
        .map_err(|error| ProtocolError::Io(format!("{path:?}: {error}")))?
        != 0
    {
        return Err(ProtocolError::InvalidField(
            "文件在扫描期间变大".to_string(),
        ));
    }
    Ok(ScannedFile {
        size: plan.size,
        sha256: hex_lower(&whole.finalize()),
        plan,
        chunks,
    })
}

/// 读取文件的第 `index` 块原始字节（Blob 模式读取整文件，单次最多 32 MiB）。
pub fn read_chunk_bytes(
    path: &Path,
    plan: &ChunkPlan,
    index: usize,
) -> Result<Vec<u8>, ProtocolError> {
    let expected = *plan.chunk_sizes.get(index).ok_or_else(|| {
        ProtocolError::InvalidField(format!("分块序号越界：{index}"))
    })?;
    let meta = std::fs::metadata(path)
        .map_err(|error| ProtocolError::Io(format!("{path:?}: {error}")))?;
    if meta.len() != plan.size {
        return Err(ProtocolError::InvalidField(format!(
            "文件大小 {} 与分块计划 {} 不一致",
            meta.len(),
            plan.size
        )));
    }
    let offset: u64 = plan.chunk_sizes[..index].iter().sum();
    let mut file =
        File::open(path).map_err(|error| ProtocolError::Io(format!("{path:?}: {error}")))?;
    if offset > 0 {
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| ProtocolError::Io(format!("{path:?}: {error}")))?;
    }
    let mut buffer = vec![0u8; expected as usize];
    if !buffer.is_empty() {
        read_exact_or_io(&mut file, &mut buffer, "读取分块")?;
    }
    Ok(buffer)
}

/// 树对象的一条文件记录（不含目录项）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeEntry {
    /// `/` 归一化的相对路径。
    pub path: String,
    /// 文件整内容的 SHA-256（大文件为流式整文件哈希）。
    pub sha: String,
    /// 文件字节数。
    pub size: u64,
    /// 是否以分块 + FileIndex 形式存储。
    pub chunked: bool,
}

/// 树对象 `t/<sha256>`：一次快照的全部文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tree {
    /// schema 版本，固定为 [`OBJECT_VERSION`]。
    pub v: u32,
    /// 按 `path` UTF-8 字节序升序排列的条目。
    pub entries: Vec<TreeEntry>,
}

fn validate_rel_path(path: &str) -> Result<(), ProtocolError> {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || crate::util::has_windows_drive_prefix(path)
    {
        return Err(ProtocolError::InvalidPath(path.to_string()));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(ProtocolError::InvalidPath(path.to_string()));
        }
    }
    Ok(())
}

fn sorted_entries(entries: &[TreeEntry]) -> Vec<TreeEntry> {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    sorted
}

impl Tree {
    /// 由条目构造并校验（自动归一化路径并按 UTF-8 字节序排序）。
    pub fn new(entries: Vec<TreeEntry>) -> Result<Self, ProtocolError> {
        let mut normalized = Vec::with_capacity(entries.len());
        for entry in entries {
            let path = crate::sync_manifest::normalize_rel_path(&entry.path);
            validate_rel_path(&path)?;
            ensure_sha256(&entry.sha)?;
            if entry.size > MAX_FILE_BYTES {
                return Err(ProtocolError::TooLarge {
                    size: entry.size,
                    max: MAX_FILE_BYTES,
                });
            }
            if entry.chunked && entry.size <= CHUNK_THRESHOLD_BYTES {
                return Err(ProtocolError::InvalidField(format!(
                    "{} 标记为 chunked 但未超过分块阈值",
                    entry.path
                )));
            }
            if !entry.chunked && entry.size > CHUNK_THRESHOLD_BYTES {
                return Err(ProtocolError::InvalidField(format!(
                    "{} 超过分块阈值却未标记 chunked",
                    entry.path
                )));
            }
            normalized.push(TreeEntry { path, ..entry });
        }
        normalized.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
        for pair in normalized.windows(2) {
            if pair[0].path == pair[1].path {
                return Err(ProtocolError::InvalidPath(format!(
                    "树中存在重复路径：{}",
                    pair[0].path
                )));
            }
        }
        Ok(Self {
            v: OBJECT_VERSION,
            entries: normalized,
        })
    }

    /// 规范 JSON 字节（始终按 `path` UTF-8 字节序升序输出）。
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let canonical = Self {
            v: self.v,
            entries: sorted_entries(&self.entries),
        };
        json_bytes(&canonical)
    }

    /// 规范 JSON 字节的 SHA-256（即对象 id）。
    pub fn sha(&self) -> String {
        sha256_hex(&self.canonical_bytes())
    }

    /// 校验树对象字段与规范排序。
    pub fn validate(&self) -> Result<(), ProtocolError> {
        check_version("v", self.v, OBJECT_VERSION)?;
        for (index, entry) in self.entries.iter().enumerate() {
            validate_rel_path(&entry.path)?;
            ensure_sha256(&entry.sha)?;
            if entry.size > MAX_FILE_BYTES {
                return Err(ProtocolError::TooLarge {
                    size: entry.size,
                    max: MAX_FILE_BYTES,
                });
            }
            if entry.chunked != (entry.size > CHUNK_THRESHOLD_BYTES) {
                return Err(ProtocolError::InvalidField(format!(
                    "{} 的 chunked 与文件大小不匹配",
                    entry.path
                )));
            }
            if index > 0 {
                let previous = &self.entries[index - 1].path;
                if previous.as_bytes() >= entry.path.as_bytes() {
                    return Err(ProtocolError::InvalidPath(format!(
                        "树条目未按 path 升序排列：{previous} 在 {} 之前",
                        entry.path
                    )));
                }
            }
        }
        Ok(())
    }

    /// 解析并严格校验 Tree（版本、路径、哈希、排序）。
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let tree: Self = parse_json(bytes)?;
        tree.validate()?;
        Ok(tree)
    }
}

/// 提交对象 `m/<sha256>`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    /// schema 版本，固定为 [`OBJECT_VERSION`]。
    pub v: u32,
    /// 单调递增的提交序号。
    pub seq: u64,
    /// 指向的树对象哈希。
    pub tree: String,
    /// 父提交哈希列表（根提交为空）。
    pub parents: Vec<String>,
    /// 设备稳定标识。
    pub device: String,
    /// 设备可读名称。
    pub device_name: String,
    /// 提交时间（Unix 毫秒）。
    pub time_ms: i64,
    /// 提交说明。
    pub message: String,
    /// 编码方式，M1 固定为 `"none"`。
    pub enc: String,
    /// 生成该提交的应用标识。
    pub app: String,
    /// 提交格式版本，固定为 [`COMMIT_FORMAT_VERSION`]。
    pub format: u32,
}

impl Commit {
    /// 以当前协议默认值构造提交。
    pub fn new(
        seq: u64,
        tree: impl Into<String>,
        parents: Vec<String>,
        device: impl Into<String>,
        device_name: impl Into<String>,
        time_ms: i64,
        message: impl Into<String>,
    ) -> Self {
        Self {
            v: OBJECT_VERSION,
            seq,
            tree: tree.into(),
            parents,
            device: device.into(),
            device_name: device_name.into(),
            time_ms,
            message: message.into(),
            enc: COMMIT_ENC_NONE.to_string(),
            app: COMMIT_APP.to_string(),
            format: COMMIT_FORMAT_VERSION,
        }
    }

    /// 规范 JSON 字节。
    pub fn canonical_bytes(&self) -> Vec<u8> {
        json_bytes(self)
    }

    /// 规范 JSON 字节的 SHA-256（即对象 id）。
    pub fn sha(&self) -> String {
        sha256_hex(&self.canonical_bytes())
    }

    /// 校验版本、格式、编码与哈希字段。
    pub fn validate(&self) -> Result<(), ProtocolError> {
        check_version("v", self.v, OBJECT_VERSION)?;
        check_version("format", self.format, COMMIT_FORMAT_VERSION)?;
        if self.enc != COMMIT_ENC_NONE {
            return Err(ProtocolError::UnsupportedValue {
                field: "enc",
                value: self.enc.clone(),
            });
        }
        if self.app.trim().is_empty() {
            return Err(ProtocolError::InvalidField("app 不能为空".to_string()));
        }
        ensure_sha256(&self.tree)?;
        for parent in &self.parents {
            ensure_sha256(parent)?;
        }
        if self.device.trim().is_empty() {
            return Err(ProtocolError::InvalidField("device 不能为空".to_string()));
        }
        Ok(())
    }

    /// 解析并校验 Commit。
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let commit: Self = parse_json(bytes)?;
        commit.validate()?;
        Ok(commit)
    }
}

/// 可变头部 `head.json`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    /// schema 版本，固定为 [`OBJECT_VERSION`]。
    pub v: u32,
    /// 当前提交序号。
    pub seq: u64,
    /// 指向的提交哈希。
    pub commit: String,
    /// 头部版本标识（ULID 或随机串）。
    pub head_id: String,
    /// 最后更新时间（Unix 毫秒）。
    pub updated_ms: i64,
    /// 最后写入的设备标识。
    pub device: String,
}

impl Head {
    /// 构造头部并填充协议版本。
    pub fn new(
        seq: u64,
        commit: impl Into<String>,
        head_id: impl Into<String>,
        updated_ms: i64,
        device: impl Into<String>,
    ) -> Self {
        Self {
            v: OBJECT_VERSION,
            seq,
            commit: commit.into(),
            head_id: head_id.into(),
            updated_ms,
            device: device.into(),
        }
    }

    /// 紧凑 JSON 字节（`head.json` 的写入格式）。
    pub fn to_json_bytes(&self) -> Vec<u8> {
        json_bytes(self)
    }

    /// 校验版本与字段约束。
    pub fn validate(&self) -> Result<(), ProtocolError> {
        check_version("v", self.v, OBJECT_VERSION)?;
        ensure_sha256(&self.commit)?;
        if self.head_id.trim().is_empty() {
            return Err(ProtocolError::InvalidField("head_id 不能为空".to_string()));
        }
        if self.device.trim().is_empty() {
            return Err(ProtocolError::InvalidField("device 不能为空".to_string()));
        }
        Ok(())
    }

    /// 解析并校验 `head.json`。
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let head: Self = parse_json(bytes)?;
        head.validate()?;
        Ok(head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_sha(byte: u8) -> String {
        format!("{byte:02x}").repeat(32)
    }

    #[test]
    fn protocol_identifier_is_strict() {
        assert!(ensure_protocol(SYNC_PROTOCOL).is_ok());
        assert!(matches!(
            ensure_protocol("fullfold-sync/2"),
            Err(ProtocolError::UnsupportedProtocol(_))
        ));
        assert_eq!(PROTOCOL_VERSION, 1);
        assert_eq!(OBJECT_VERSION, 1);
    }

    #[test]
    fn object_key_paths_round_trip() {
        let sha = sample_sha(0xab);
        for (key, path) in [
            (ObjectKey::Blob(sha.clone()), format!("o/{sha}")),
            (ObjectKey::Chunk(sha.clone()), format!("c/{sha}")),
            (ObjectKey::FileIndex(sha.clone()), format!("i/{sha}")),
            (ObjectKey::Tree(sha.clone()), format!("t/{sha}")),
            (ObjectKey::Commit(sha.clone()), format!("m/{sha}")),
        ] {
            assert_eq!(key.relative_path(), path);
            assert_eq!(ObjectKey::parse_relative(&path).unwrap(), key);
            assert_eq!(key.sha(), sha);
        }
        assert!(ObjectKey::parse_relative("x/zz").is_err());
    }

    #[test]
    fn chunk_plan_threshold_and_limits() {
        let blob = chunk_plan(CHUNK_THRESHOLD_BYTES).unwrap();
        assert!(!blob.chunked);
        assert_eq!(blob.chunk_sizes, vec![CHUNK_THRESHOLD_BYTES]);
        let chunked = chunk_plan(CHUNK_THRESHOLD_BYTES + 1).unwrap();
        assert!(chunked.chunked);
        assert_eq!(chunked.chunk_count(), 5);
        assert_eq!(chunked.chunk_sizes[4], 1);
        assert_eq!(chunked.chunk_sizes.iter().sum::<u64>(), CHUNK_THRESHOLD_BYTES + 1);
        assert!(chunk_plan(MAX_FILE_BYTES).is_ok());
        assert!(matches!(
            chunk_plan(MAX_FILE_BYTES + 1),
            Err(ProtocolError::TooLarge { .. })
        ));
    }

    #[test]
    fn tree_canonicalizes_and_rejects_bad_versions() {
        let a = TreeEntry {
            path: "b/二.txt".to_string(),
            sha: sample_sha(1),
            size: 3,
            chunked: false,
        };
        let b = TreeEntry {
            path: "a.txt".to_string(),
            sha: sample_sha(2),
            size: 4,
            chunked: false,
        };
        let tree = Tree::new(vec![a.clone(), b.clone()]).unwrap();
        assert_eq!(tree.entries[0].path, "a.txt");
        let bytes = tree.canonical_bytes();
        assert_eq!(Tree::parse(&bytes).unwrap(), tree);
        assert_eq!(tree.sha(), sha256_hex(&bytes));

        let mut bad = tree.clone();
        bad.v = 2;
        assert!(matches!(
            Tree::parse(&bad.canonical_bytes()),
            Err(ProtocolError::UnsupportedVersion { field: "v", .. })
        ));
        let unsorted = format!(
            "{{\"v\":1,\"entries\":[{{\"path\":\"b\",\"sha\":\"{}\",\"size\":1,\"chunked\":false}},{{\"path\":\"a\",\"sha\":\"{}\",\"size\":1,\"chunked\":false}}]}}",
            sample_sha(1),
            sample_sha(2)
        );
        assert!(matches!(
            Tree::parse(unsorted.as_bytes()),
            Err(ProtocolError::InvalidPath(_))
        ));
    }

    #[test]
    fn commit_and_head_validate_versions() {
        let commit = Commit::new(
            1,
            sample_sha(3),
            vec![],
            "alice-device",
            "Alice 的电脑",
            1_700_000_000_000,
            "首次同步",
        );
        let bytes = commit.canonical_bytes();
        assert_eq!(Commit::parse(&bytes).unwrap(), commit);
        assert_eq!(commit.sha(), sha256_hex(&bytes));
        let mut bad = commit.clone();
        bad.format = 2;
        assert!(Commit::parse(&bad.canonical_bytes()).is_err());
        bad = commit;
        bad.enc = "aes".to_string();
        assert!(Commit::parse(&bad.canonical_bytes()).is_err());

        let head = Head::new(1, sample_sha(4), "01hzheadid", 1_700_000_000_000, "alice-device");
        assert_eq!(Head::parse(&head.to_json_bytes()).unwrap(), head);
        let mut bad_head = head;
        bad_head.commit = "not-a-sha".to_string();
        assert!(Head::parse(&bad_head.to_json_bytes()).is_err());
    }

    #[test]
    fn file_index_validates_layout() {
        let chunk = ChunkSpec {
            sha: sample_sha(5),
            size: CHUNK_SIZE_BYTES,
        };
        let tail = ChunkSpec {
            sha: sample_sha(6),
            size: 10,
        };
        let index = FileIndex::new(
            sample_sha(7),
            CHUNK_SIZE_BYTES + 10,
            vec![chunk.clone(), tail],
        )
        .unwrap();
        assert_eq!(FileIndex::parse(&index.canonical_bytes()).unwrap(), index);
        assert_eq!(index.sha(), sha256_hex(&index.canonical_bytes()));
        let bad = FileIndex::new(sample_sha(7), CHUNK_SIZE_BYTES + 11, vec![
            chunk,
            ChunkSpec {
                sha: sample_sha(6),
                size: 10,
            },
        ]);
        assert!(bad.is_err());
    }

    #[test]
    fn file_index_object_is_keyed_by_whole_file_sha() {
        let chunk = ChunkSpec {
            sha: sample_sha(5),
            size: CHUNK_SIZE_BYTES,
        };
        let tail = ChunkSpec {
            sha: sample_sha(6),
            size: 10,
        };
        let file_sha = sample_sha(7);
        let index = FileIndex::new(
            file_sha.clone(),
            CHUNK_SIZE_BYTES + 10,
            vec![chunk, tail],
        )
        .unwrap();
        let bytes = index.canonical_bytes();
        let key = ObjectKey::FileIndex(file_sha);
        assert!(verify_object_for_key(&key, &bytes).is_ok());
        // 键哈希与清单 sha256 不一致必须拒绝。
        assert!(matches!(
            verify_object_for_key(&ObjectKey::FileIndex(sample_sha(8)), &bytes),
            Err(ProtocolError::HashMismatch { .. })
        ));
        // 非规范 JSON 字节必须拒绝。
        let pretty = serde_json::to_vec_pretty(&index).unwrap();
        assert!(verify_object_for_key(&key, &pretty).is_err());
    }

    #[test]
    fn verify_object_reports_mismatch() {
        let bytes = b"hello";
        let sha = sha256_hex(bytes);
        assert!(verify_object(bytes, &sha).is_ok());
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert!(matches!(
            verify_object(bytes, &sample_sha(0)),
            Err(ProtocolError::HashMismatch { .. })
        ));
        assert!(matches!(
            verify_object(bytes, "XYZ"),
            Err(ProtocolError::InvalidSha256(_))
        ));
    }

    #[test]
    fn scan_file_and_read_chunks_small_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("small.bin");
        std::fs::write(&path, b"fullfold sync").unwrap();
        let scanned = scan_file(&path).unwrap();
        assert!(!scanned.plan.chunked);
        assert_eq!(scanned.sha256, sha256_hex(b"fullfold sync"));
        assert_eq!(scanned.chunks.len(), 1);
        assert_eq!(scanned.chunks[0].sha, scanned.sha256);
        assert_eq!(read_chunk_bytes(&path, &scanned.plan, 0).unwrap(), b"fullfold sync");
        assert!(read_chunk_bytes(&path, &scanned.plan, 1).is_err());
    }
}
