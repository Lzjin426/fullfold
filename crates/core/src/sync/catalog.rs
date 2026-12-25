//! Catalog（轻量只读目录）数据模型、规范 JSON、校验与图库构建。
//!
//! 唯一真相源见 `docs/SYNC-MOBILE-CONTRACT.md` 第 3–6 节与
//! `services/cloud-sync-worker/src/catalog.js`；本模块与 Worker 逐字节一致：
//! 紧凑无空白、固定字段序、未知字段拒绝、`library_id` 绑定、分片按 `id` UTF-8 字节升序。
//! catalog 只是派生缓存，可随时丢弃重建，不写 Truth（只可能在 `.fullfold/cache/` 写预览缓存）。

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::sync::protocol::{is_valid_sha256_hex, sha256_hex, ProtocolError};

/// catalog manifest 版本（必须为 1）。
pub const CATALOG_VERSION: u32 = 1;
/// catalog 分片版本（必须为 1）。
pub const CATALOG_SHARD_VERSION: u32 = 1;
/// 可变清单相对库根/远端前缀的固定路径。
pub const CATALOG_MANIFEST_PATH: &str = "catalog/manifest.json";
/// manifest 允许的最大分片数。
pub const CATALOG_MAX_SHARDS: usize = 4096;
/// 单个分片（及单个预览对象）规范字节上限：32 MiB（既有单对象上限）。
pub const CATALOG_SHARD_MAX_BYTES: i64 = 33_554_432;
/// 分片规范字节目标：512 KiB（移动端首屏请求数与延迟的折中）。
pub const CATALOG_SHARD_TARGET_BYTES: usize = 512 * 1024;
/// 单分片最多条目数。
pub const CATALOG_MAX_ITEMS_PER_SHARD: usize = 10_000;
/// 条目 `folders` 最多项数。
pub const CATALOG_MAX_FOLDERS: usize = 64;
/// 条目 `tags` 最多项数。
pub const CATALOG_MAX_TAGS: usize = 128;
/// `folders` / `tags` 单项最大长度（按 JS UTF-16 码元计，与 Worker 对齐）。
pub const CATALOG_MAX_LABEL_UNITS: usize = 128;
/// JSON 安全整数上限（2^53 - 1）。
pub const CATALOG_MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
/// 契约允许的预览长边最小值。
pub const CATALOG_PREVIEW_LONG_EDGE_MIN: u32 = 256;
/// 契约允许的预览长边最大值。
pub const CATALOG_PREVIEW_LONG_EDGE_MAX: u32 = 512;
/// 契约允许的预览格式（顺序与 `protocol.json` / `vectors.json` 一致）。
pub const CATALOG_PREVIEW_FORMATS: [&str; 3] = ["webp", "png", "jpeg"];
/// 透明源图允许的预览格式。
pub const CATALOG_PREVIEW_TRANSPARENT_FORMATS: [&str; 2] = ["webp", "png"];

const MANIFEST_FIELDS: [&str; 5] = [
    "v",
    "library_id",
    "item_count",
    "generated_at_ms",
    "shards",
];
const MANIFEST_SHARD_FIELDS: [&str; 2] = ["sha256", "bytes"];
const SHARD_FIELDS: [&str; 3] = ["v", "library_id", "items"];
const SHARD_ITEM_FIELDS: [&str; 13] = [
    "id",
    "kind",
    "title",
    "folders",
    "tags",
    "status",
    "deleted",
    "added_at_ms",
    "updated_at_ms",
    "bytes",
    "sha256",
    "content_sha256",
    "preview",
];
const PREVIEW_FIELDS: [&str; 5] = ["sha256", "bytes", "w", "h", "format"];

/// 返回 catalog manifest 的契约相对路径（`catalog/manifest.json`）。
pub fn catalog_manifest_path() -> &'static str {
    CATALOG_MANIFEST_PATH
}

/// 预览图格式（与分片条目 `preview.format` 一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogPreviewFormat {
    /// WebP（可保留透明）。
    Webp,
    /// 带 alpha 的 PNG（透明图默认输出）。
    Png,
    /// JPEG（不透明图默认输出）。
    Jpeg,
}

impl CatalogPreviewFormat {
    /// 契约字符串取值。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }

    /// 解析契约字符串；未知值返回 `None`。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "webp" => Some(Self::Webp),
            "png" => Some(Self::Png),
            "jpeg" => Some(Self::Jpeg),
            _ => None,
        }
    }

    /// 该格式是否允许承载透明通道。
    pub fn supports_transparency(self) -> bool {
        matches!(self, Self::Webp | Self::Png)
    }
}

/// 条目类型（`image` / `article` / `video`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogItemKind {
    /// 图片。
    Image,
    /// 文章（网页剪藏）。
    Article,
    /// 视频剪藏（目录仅含封面与元数据）。
    Video,
}

impl CatalogItemKind {
    /// 契约字符串取值。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Article => "article",
            Self::Video => "video",
        }
    }
}

/// 条目状态（`inbox` / `filed` / `archived`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogItemStatus {
    /// 收件箱。
    Inbox,
    /// 已整理。
    Filed,
    /// 归档。
    Archived,
}

impl CatalogItemStatus {
    /// 契约字符串取值。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Filed => "filed",
            Self::Archived => "archived",
        }
    }
}

/// 分片条目的预览引用，字段序固定 `{sha256, bytes, w, h, format}`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogPreview {
    /// 预览字节的 SHA-256（小写 64 hex），对象键为 `o/<sha256>`。
    pub sha256: String,
    /// 预览字节长度，`1..=33554432`。
    pub bytes: i64,
    /// 预览图宽（`1..=65535`）。
    pub w: u32,
    /// 预览图高（`1..=65535`）。
    pub h: u32,
    /// 预览格式。
    pub format: CatalogPreviewFormat,
}

/// 分片条目，字段序固定（与 `SHARD_ITEM_FIELDS` 一致）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogItem {
    /// 稳定条目 ID（`^[A-Za-z0-9_-]{1,128}$`）。
    pub id: String,
    /// 条目类型。
    pub kind: CatalogItemKind,
    /// 列表/搜索标题。
    pub title: String,
    /// 文件夹 ID 列表（≤64 项，每项非空 ≤128 字符）。
    pub folders: Vec<String>,
    /// 标签列表（≤128 项，每项非空 ≤128 字符）。
    pub tags: Vec<String>,
    /// 条目状态。
    pub status: CatalogItemStatus,
    /// 是否在回收站（`deleted_at` 非空）。
    pub deleted: bool,
    /// 添加时间（Unix 毫秒，≥0）。
    pub added_at_ms: i64,
    /// 最近更新时间（Unix 毫秒，≥0；缺失回退 `added_at`）。
    pub updated_at_ms: i64,
    /// 条目内容字节数（≥0）。
    pub bytes: i64,
    /// 内容哈希（64 hex）或 `null`。
    pub sha256: Option<String>,
    /// 视频等完整文件内容哈希（64 hex）或 `null`。
    pub content_sha256: Option<String>,
    /// 预览引用；无预览为 `null`。
    pub preview: Option<CatalogPreview>,
}

/// Catalog 分片，字段序固定 `{v, library_id, items}`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogShard {
    /// 分片版本（必须为 1）。
    pub v: u32,
    /// 所属库 ID（必须与本库 manifest/连接一致）。
    pub library_id: String,
    /// 条目列表，按 `id` UTF-8 字节严格升序，最多 10000 条。
    pub items: Vec<CatalogItem>,
}

/// manifest 中的分片引用 `{sha256, bytes}`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogShardRef {
    /// 分片规范字节的 SHA-256。
    pub sha256: String,
    /// 分片规范字节长度，`1..=33554432`。
    pub bytes: i64,
}

/// Catalog manifest，字段序固定 `{v, library_id, item_count, generated_at_ms, shards}`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogManifest {
    /// manifest 版本（必须为 1）。
    pub v: u32,
    /// 库 ID（`^[A-Za-z0-9_-]{1,128}$`）。
    pub library_id: String,
    /// 目录内条目总数（含归档/回收站）。
    pub item_count: i64,
    /// 生成时间（Unix 毫秒）。
    pub generated_at_ms: i64,
    /// 分片引用列表，顺序即条目顺序。
    pub shards: Vec<CatalogShardRef>,
}

/// catalog ID（`library_id` 与条目 `id`）合法性：`^[A-Za-z0-9_-]{1,128}$`。
pub fn is_valid_catalog_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// 校验 manifest 字段值（不检查 JSON 未知字段，反序列化类型已由 `deny_unknown_fields` 保证）。
pub fn validate_catalog_manifest(
    manifest: &CatalogManifest,
    expected_library_id: Option<&str>,
) -> Result<(), ProtocolError> {
    if manifest.v != CATALOG_VERSION {
        return Err(ProtocolError::UnsupportedVersion {
            field: "catalog.v",
            found: manifest.v,
            expected: CATALOG_VERSION,
        });
    }
    validate_library_id(&manifest.library_id)?;
    if let Some(expected) = expected_library_id {
        if manifest.library_id != expected {
            return Err(ProtocolError::InvalidField(format!(
                "catalog manifest library_id={} 与期望 {expected} 不符",
                manifest.library_id
            )));
        }
    }
    ensure_safe_nonnegative("catalog.item_count", manifest.item_count)?;
    ensure_safe_nonnegative("catalog.generated_at_ms", manifest.generated_at_ms)?;
    if manifest.shards.len() > CATALOG_MAX_SHARDS {
        return Err(ProtocolError::InvalidField(format!(
            "catalog.shards 最多 {CATALOG_MAX_SHARDS} 项，实际 {}",
            manifest.shards.len()
        )));
    }
    if manifest.item_count == 0 && !manifest.shards.is_empty() {
        return Err(ProtocolError::InvalidField(
            "catalog.item_count=0 时 shards 必须为空".to_string(),
        ));
    }
    if manifest.item_count > 0 && manifest.shards.is_empty() {
        return Err(ProtocolError::InvalidField(
            "catalog.item_count>0 时 shards 不能为空".to_string(),
        ));
    }
    let mut seen = BTreeSet::new();
    for shard in &manifest.shards {
        ensure_sha256("catalog.shards[].sha256", &shard.sha256)?;
        if !seen.insert(shard.sha256.as_str()) {
            return Err(ProtocolError::InvalidField(format!(
                "catalog.shards 中 sha256 重复：{}",
                shard.sha256
            )));
        }
        if shard.bytes <= 0 || shard.bytes > CATALOG_SHARD_MAX_BYTES {
            return Err(ProtocolError::InvalidField(format!(
                "catalog.shards[].bytes 必须在 1..={CATALOG_SHARD_MAX_BYTES}，实际 {}",
                shard.bytes
            )));
        }
    }
    Ok(())
}

/// 校验分片字段值（含条目字段、升序与数量上限）。
pub fn validate_catalog_shard(
    shard: &CatalogShard,
    expected_library_id: Option<&str>,
) -> Result<(), ProtocolError> {
    if shard.v != CATALOG_SHARD_VERSION {
        return Err(ProtocolError::UnsupportedVersion {
            field: "catalog.shard.v",
            found: shard.v,
            expected: CATALOG_SHARD_VERSION,
        });
    }
    validate_library_id(&shard.library_id)?;
    if let Some(expected) = expected_library_id {
        if shard.library_id != expected {
            return Err(ProtocolError::InvalidField(format!(
                "catalog 分片 library_id={} 与期望 {expected} 不符",
                shard.library_id
            )));
        }
    }
    if shard.items.len() > CATALOG_MAX_ITEMS_PER_SHARD {
        return Err(ProtocolError::InvalidField(format!(
            "catalog 分片最多 {CATALOG_MAX_ITEMS_PER_SHARD} 条，实际 {}",
            shard.items.len()
        )));
    }
    let mut previous: Option<&str> = None;
    for item in &shard.items {
        validate_catalog_item(item)?;
        if let Some(previous) = previous {
            if previous.as_bytes() >= item.id.as_bytes() {
                return Err(ProtocolError::InvalidField(format!(
                    "catalog 分片条目 id 必须按 UTF-8 字节严格升序：{previous} 后出现 {}",
                    item.id
                )));
            }
        }
        previous = Some(&item.id);
    }
    Ok(())
}

/// 序列化 manifest 为规范 JSON（紧凑无空白、字段序固定）。
pub fn canonical_manifest_json(manifest: &CatalogManifest) -> String {
    serde_json::to_string(manifest).expect("CatalogManifest 仅含基础类型，序列化不会失败")
}

/// 序列化分片为规范 JSON（紧凑无空白、字段序固定）。
pub fn canonical_shard_json(shard: &CatalogShard) -> String {
    serde_json::to_string(shard).expect("CatalogShard 仅含基础类型，序列化不会失败")
}

/// 计算 manifest etag：`sha256_hex(canonical_manifest_bytes)`。
pub fn catalog_manifest_etag(manifest: &CatalogManifest) -> String {
    sha256_hex(canonical_manifest_json(manifest).as_bytes())
}

/// 计算分片内容地址：`sha256_hex(canonical_shard_bytes)`（对象键 `o/<sha>`）。
pub fn catalog_shard_sha256(shard: &CatalogShard) -> String {
    sha256_hex(canonical_shard_json(shard).as_bytes())
}

/// 严格解析并校验 manifest：要求字段集合与 Worker `hasExactKeys` 一致，拒绝未知/缺失字段。
pub fn parse_catalog_manifest(
    bytes: &[u8],
    expected_library_id: Option<&str>,
) -> Result<CatalogManifest, ProtocolError> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| ProtocolError::InvalidJson(error.to_string()))?;
    ensure_exact_keys(&value, &MANIFEST_FIELDS, "catalog manifest")?;
    let shards = value
        .get("shards")
        .and_then(|value| value.as_array())
        .ok_or_else(|| ProtocolError::InvalidJson("catalog.shards 必须是数组".to_string()))?;
    for shard in shards {
        ensure_exact_keys(shard, &MANIFEST_SHARD_FIELDS, "catalog manifest shard")?;
    }
    let manifest: CatalogManifest = serde_json::from_value(value)
        .map_err(|error| ProtocolError::InvalidJson(error.to_string()))?;
    validate_catalog_manifest(&manifest, expected_library_id)?;
    Ok(manifest)
}

/// 严格解析并校验分片：要求顶层、条目与预览字段集合与 Worker `hasExactKeys` 一致。
pub fn parse_catalog_shard(
    bytes: &[u8],
    expected_library_id: Option<&str>,
) -> Result<CatalogShard, ProtocolError> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| ProtocolError::InvalidJson(error.to_string()))?;
    ensure_exact_keys(&value, &SHARD_FIELDS, "catalog shard")?;
    let items = value
        .get("items")
        .and_then(|value| value.as_array())
        .ok_or_else(|| ProtocolError::InvalidJson("catalog shard.items 必须是数组".to_string()))?;
    for item in items {
        ensure_exact_keys(item, &SHARD_ITEM_FIELDS, "catalog shard item")?;
        if let Some(preview) = item.get("preview") {
            if !preview.is_null() {
                ensure_exact_keys(preview, &PREVIEW_FIELDS, "catalog shard item.preview")?;
            }
        }
    }
    let shard: CatalogShard = serde_json::from_value(value)
        .map_err(|error| ProtocolError::InvalidJson(error.to_string()))?;
    validate_catalog_shard(&shard, expected_library_id)?;
    Ok(shard)
}

pub(super) fn validate_library_id(value: &str) -> Result<(), ProtocolError> {
    if is_valid_catalog_id(value) {
        Ok(())
    } else {
        Err(ProtocolError::InvalidField(format!(
            "catalog library_id 非法：{value}"
        )))
    }
}

fn ensure_sha256(field: &str, value: &str) -> Result<(), ProtocolError> {
    if is_valid_sha256_hex(value) {
        Ok(())
    } else {
        Err(ProtocolError::InvalidField(format!(
            "{field} 必须是 64 位小写十六进制 SHA-256"
        )))
    }
}

pub(super) fn ensure_safe_nonnegative(field: &str, value: i64) -> Result<(), ProtocolError> {
    if (0..=CATALOG_MAX_SAFE_INTEGER).contains(&value) {
        Ok(())
    } else {
        Err(ProtocolError::InvalidField(format!(
            "{field} 必须是 0..={CATALOG_MAX_SAFE_INTEGER} 的安全整数，实际 {value}"
        )))
    }
}

fn ensure_exact_keys(
    value: &serde_json::Value,
    keys: &[&str],
    what: &str,
) -> Result<(), ProtocolError> {
    let Some(object) = value.as_object() else {
        return Err(ProtocolError::InvalidJson(format!("{what} 必须是 JSON 对象")));
    };
    if object.len() != keys.len() || keys.iter().any(|key| !object.contains_key(*key)) {
        return Err(ProtocolError::InvalidJson(format!(
            "{what} 字段集合与契约不符（未知或缺失字段）"
        )));
    }
    Ok(())
}

fn validate_preview(preview: &CatalogPreview) -> Result<(), ProtocolError> {
    ensure_sha256("preview.sha256", &preview.sha256)?;
    if preview.bytes <= 0 || preview.bytes > CATALOG_SHARD_MAX_BYTES {
        return Err(ProtocolError::InvalidField(format!(
            "preview.bytes 必须在 1..={CATALOG_SHARD_MAX_BYTES}，实际 {}",
            preview.bytes
        )));
    }
    if preview.w == 0 || preview.w > 65_535 || preview.h == 0 || preview.h > 65_535 {
        return Err(ProtocolError::InvalidField(format!(
            "preview.w/h 必须在 1..=65535，实际 {}x{}",
            preview.w, preview.h
        )));
    }
    Ok(())
}

fn validate_label_list(
    field: &str,
    values: &[String],
    max_items: usize,
) -> Result<(), ProtocolError> {
    if values.len() > max_items {
        return Err(ProtocolError::InvalidField(format!(
            "{field} 最多 {max_items} 项，实际 {}",
            values.len()
        )));
    }
    for value in values {
        if value.is_empty() || value.encode_utf16().count() > CATALOG_MAX_LABEL_UNITS {
            return Err(ProtocolError::InvalidField(format!(
                "{field} 每项必须非空且不超过 {CATALOG_MAX_LABEL_UNITS} 个字符"
            )));
        }
    }
    Ok(())
}

pub(super) fn validate_catalog_item(item: &CatalogItem) -> Result<(), ProtocolError> {
    if !is_valid_catalog_id(&item.id) {
        return Err(ProtocolError::InvalidField(format!(
            "catalog 条目 id 非法：{}",
            item.id
        )));
    }
    validate_label_list("item.folders", &item.folders, CATALOG_MAX_FOLDERS)?;
    validate_label_list("item.tags", &item.tags, CATALOG_MAX_TAGS)?;
    ensure_safe_nonnegative("item.added_at_ms", item.added_at_ms)?;
    ensure_safe_nonnegative("item.updated_at_ms", item.updated_at_ms)?;
    ensure_safe_nonnegative("item.bytes", item.bytes)?;
    if let Some(sha) = &item.sha256 {
        ensure_sha256("item.sha256", sha)?;
    }
    if let Some(sha) = &item.content_sha256 {
        ensure_sha256("item.content_sha256", sha)?;
    }
    if let Some(preview) = &item.preview {
        validate_preview(preview)?;
    }
    Ok(())
}


mod build;
pub(crate) mod publish;

pub use build::{
    build_catalog, build_catalog_scoped, build_catalog_shards, catalog_scope_includes, BuiltCatalog,
};
