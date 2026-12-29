//! 共享轻量目录的数据结构、校验与只读缓存公共逻辑。
//!
//! 远端只读方按清单读取最近条目所需的分页页与小预览；正文与媒体仅在点名请求时
//! 从内容寻址附件读取并校验长度与 SHA-256。写端在批次提交后增量更新受影响页。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{CoreError, Result};
use crate::sync::protocol::{validate_item_id, validate_library_id, validate_sha256};
use crate::sync::storage::SyncStorage;
use crate::util::hex_lower;

/// 单个目录页最多容纳的条目数（最近 30 条为一页）。
pub const CATALOG_PAGE_SIZE: usize = 30;
/// 首次只读打开默认读取的最近条目数。
pub const CATALOG_RECENT_LIMIT: usize = 30;
/// 轻量目录数据版本。
pub(crate) const CATALOG_VERSION: u32 = 1;
/// 目录清单键。
pub(crate) const CATALOG_MANIFEST_KEY: &str = "catalog/manifest.json";
/// 目录分页键前缀。
pub(crate) const CATALOG_PAGES_PREFIX: &str = "catalog/pages/";
/// 独立小预览键前缀。
pub(crate) const CATALOG_PREVIEWS_PREFIX: &str = "catalog/previews/";
/// 条目所属目录页指针键前缀（仅写端使用）。
pub(crate) const CATALOG_MEMBERS_PREFIX: &str = "catalog/members/";

/// 目录条目的内容引用：远端键、可选条目内相对路径、内容哈希与字节数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogBlobRef {
    /// 远端对象键（正文/媒体为 `attachments/<sha256>`，预览为 `catalog/previews/<sha>.<ext>`）。
    pub key: String,
    /// 条目内原始相对路径（预览无此字段）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// 内容 SHA-256（小写十六进制）。
    pub sha256: String,
    /// 内容字节数。
    pub bytes: u64,
}

/// 轻量目录中的一条条目摘要与按需内容引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    /// 条目 ID。
    pub id: String,
    /// 该摘要对应写端版本戳。
    pub version: String,
    /// 添加时间（unix 毫秒），用于最近排序与分页。
    pub added_at_ms: i64,
    /// 条目类型：`image` / `article` / `video`。
    pub kind: String,
    /// 标题。
    pub title: String,
    /// 标签（已归一化排序）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// 备注摘要文本。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// 条目状态：`inbox` / `filed` / `archived`。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub status: String,
    /// 是否位于回收站（目录保留位置，只读端默认过滤）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    /// 独立小预览引用（空预览为 `None`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<CatalogBlobRef>,
    /// 文章正文引用（`files/content.md`）；非文章为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<CatalogBlobRef>,
    /// 按需媒体引用（图片原件/文章配图）；视频原件不自动同步，因此不含视频原件。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<CatalogBlobRef>,
    /// 写端内部预览复用指纹（不参与只读端展示）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_source: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// 只读目录返回的一条条目及已校验的小预览。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItem {
    /// 条目摘要与按需引用。
    pub entry: CatalogEntry,
    /// 小预览字节；条目没有可用预览时为 `None`。
    pub preview: Option<Vec<u8>>,
}

/// 一页只读目录结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSlice {
    /// 本页可见条目（已过滤删除项）。
    pub items: Vec<CatalogItem>,
    /// 下一页游标；没有更多页时为 `None`。
    pub next_cursor: Option<String>,
}

/// 写端目录重建报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogRebuildReport {
    /// 收录的条目数。
    pub entries: usize,
    /// 写出的目录页数。
    pub pages: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CatalogPageMeta {
    pub key: String,
    pub page_id: String,
    pub sha256: String,
    pub bytes: u64,
    pub count: usize,
    pub live_count: usize,
    pub newest_ms: i64,
    pub oldest_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CatalogManifest {
    pub protocol: u32,
    pub library_id: String,
    pub catalog_version: u32,
    pub epoch: String,
    pub page_size: usize,
    pub pages: Vec<CatalogPageMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CatalogPage {
    pub protocol: u32,
    pub library_id: String,
    pub catalog_version: u32,
    pub page_id: String,
    pub entries: Vec<CatalogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CatalogMember {
    pub protocol: u32,
    pub library_id: String,
    pub catalog_version: u32,
    pub epoch: String,
    pub page_id: String,
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

pub(crate) fn member_key(item_id: &str) -> String {
    format!("{CATALOG_MEMBERS_PREFIX}{item_id}.json")
}

pub(crate) fn validate_manifest(manifest: &CatalogManifest, expected_library: &str) -> Result<()> {
    if manifest.protocol > crate::sync::protocol::SYNC_PROTOCOL {
        return Err(CoreError::Unsupported(format!(
            "远端轻量目录协议版本过高：{}",
            manifest.protocol
        )));
    }
    if manifest.protocol != crate::sync::protocol::SYNC_PROTOCOL {
        return Err(CoreError::Unsupported(format!(
            "不支持的远端轻量目录协议版本：{}",
            manifest.protocol
        )));
    }
    if manifest.catalog_version != CATALOG_VERSION {
        return Err(CoreError::Unsupported(format!(
            "不支持的远端轻量目录数据版本：{}",
            manifest.catalog_version
        )));
    }
    validate_library_id(&manifest.library_id)?;
    if manifest.library_id != expected_library {
        return Err(CoreError::Corrupt(format!(
            "轻量目录绑定图库 {}，与当前图库 {} 不一致",
            manifest.library_id, expected_library
        )));
    }
    if manifest.page_size != CATALOG_PAGE_SIZE {
        return Err(CoreError::Corrupt("轻量目录页大小不受支持".to_string()));
    }
    if manifest.epoch.is_empty() || manifest.epoch.len() > 128 {
        return Err(CoreError::Corrupt("轻量目录时代标识非法".to_string()));
    }
    if manifest.pages.len() > 100_000 {
        return Err(CoreError::Corrupt("轻量目录页数超过上限".to_string()));
    }
    for page in &manifest.pages {
        validate_key(&page.key, CATALOG_PAGES_PREFIX)?;
        validate_sha256(&page.sha256)?;
        if page.bytes == 0 || page.count > CATALOG_PAGE_SIZE {
            return Err(CoreError::Corrupt("轻量目录页元信息非法".to_string()));
        }
        validate_item_id(&page.page_id)?;
    }
    Ok(())
}

pub(crate) fn validate_page(
    page: &CatalogPage,
    meta: &CatalogPageMeta,
    expected_library: &str,
) -> Result<()> {
    if page.protocol != crate::sync::protocol::SYNC_PROTOCOL
        || page.catalog_version != CATALOG_VERSION
        || page.library_id != expected_library
    {
        return Err(CoreError::Corrupt("轻量目录页头与清单不一致".to_string()));
    }
    if page.page_id != meta.page_id || page.entries.len() != meta.count {
        return Err(CoreError::Corrupt("轻量目录页内容与清单不一致".to_string()));
    }
    for entry in &page.entries {
        validate_entry(entry)?;
    }
    Ok(())
}

pub(crate) fn validate_entry(entry: &CatalogEntry) -> Result<()> {
    validate_item_id(&entry.id)?;
    if entry.version.is_empty() || entry.version.len() > 200 {
        return Err(CoreError::Corrupt("轻量目录条目版本非法".to_string()));
    }
    if entry.title.len() > 64 * 1024 {
        return Err(CoreError::Corrupt("轻量目录条目标题过长".to_string()));
    }
    if !matches!(entry.kind.as_str(), "image" | "article" | "video") {
        return Err(CoreError::Corrupt("轻量目录条目类型非法".to_string()));
    }
    if let Some(preview) = &entry.preview {
        validate_blob(preview, CATALOG_PREVIEWS_PREFIX, false)?;
    }
    if let Some(body) = &entry.body {
        validate_blob(body, "attachments/", true)?;
    }
    if entry.media.len() > crate::sync::protocol::MAX_ATTACHMENTS_PER_ITEM {
        return Err(CoreError::Corrupt("轻量目录媒体引用过多".to_string()));
    }
    for media in &entry.media {
        validate_blob(media, "attachments/", true)?;
    }
    Ok(())
}

pub(crate) fn validate_key(key: &str, prefix: &str) -> Result<()> {
    if !key.starts_with(prefix) {
        return Err(CoreError::Corrupt(format!("轻量目录引用键非法：{key}")));
    }
    let tail = &key[prefix.len()..];
    if tail.is_empty()
        || tail.contains('/')
        || tail.contains('\\')
        || tail.contains("..")
        || tail.contains('\0')
    {
        return Err(CoreError::Corrupt(format!("轻量目录引用键非法：{key}")));
    }
    Ok(())
}

pub(crate) fn validate_blob(blob: &CatalogBlobRef, prefix: &str, require_path: bool) -> Result<()> {
    validate_key(&blob.key, prefix)?;
    validate_sha256(&blob.sha256)?;
    if blob.bytes == 0 {
        return Err(CoreError::Corrupt("轻量目录引用字节数非法".to_string()));
    }
    if require_path && blob.path.is_none() {
        return Err(CoreError::Corrupt("轻量目录内容引用缺少路径".to_string()));
    }
    Ok(())
}

pub(crate) fn parse_manifest(bytes: &[u8], expected_library: &str) -> Result<CatalogManifest> {
    let manifest: CatalogManifest = serde_json::from_slice(bytes)
        .map_err(|error| CoreError::Corrupt(format!("轻量目录清单损坏：{error}")))?;
    validate_manifest(&manifest, expected_library)?;
    Ok(manifest)
}

pub(crate) fn parse_page(
    bytes: &[u8],
    meta: &CatalogPageMeta,
    expected_library: &str,
) -> Result<CatalogPage> {
    if bytes.len() as u64 != meta.bytes || sha256_hex(bytes) != meta.sha256 {
        return Err(CoreError::Corrupt(format!(
            "轻量目录页校验失败：{}",
            meta.key
        )));
    }
    let page: CatalogPage = serde_json::from_slice(bytes)
        .map_err(|error| CoreError::Corrupt(format!("轻量目录页解析失败：{error}")))?;
    validate_page(&page, meta, expected_library)?;
    Ok(page)
}

/// 读取远端清单；缺失时给出旧版/需重建的明确提示。
pub(crate) fn fetch_manifest(
    storage: &dyn SyncStorage,
    expected_library: &str,
) -> Result<CatalogManifest> {
    let bytes = storage.get(CATALOG_MANIFEST_KEY)?.ok_or_else(|| {
        CoreError::Unsupported(
            "远端图库没有轻量目录（可能是旧版写端），请先用新版写端重建目录".to_string(),
        )
    })?;
    parse_manifest(&bytes, expected_library)
}

/// 供写端构建条目：条目内全部候选附件引用（按路径排序，已排除视频原件）。
pub(crate) fn media_ref(
    attachments: &[crate::sync::AttachmentRef],
    path: &str,
) -> Option<CatalogBlobRef> {
    attachments
        .iter()
        .find(|attachment| attachment.path == path)
        .map(|attachment| CatalogBlobRef {
            key: format!("attachments/{}", attachment.sha256),
            path: Some(attachment.path.clone()),
            sha256: attachment.sha256.clone(),
            bytes: attachment.bytes,
        })
}
