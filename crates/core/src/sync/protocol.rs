//! 同步协议的数据结构、校验与可交换合并（纯函数）。

use std::collections::{BTreeSet, HashSet};
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::api::{CoreError, Result};
use crate::model::{ItemJson, MAX_ITEM_SCHEMA_VERSION};
use crate::util::{has_windows_drive_prefix, normalize_tags, rfc3339_to_ms};

/// 当前同步协议版本（唯一受支持版本；旧格式测试库不再兼容）。
pub const SYNC_PROTOCOL_V2: u32 = 2;
/// 当前同步协议版本；新图库、远端库头、批次与进度都使用 v2。
pub const SYNC_PROTOCOL: u32 = SYNC_PROTOCOL_V2;
/// 本机可读取的最高同步协议版本；高于此版本的远端会被明确拒绝。
pub const SYNC_PROTOCOL_LATEST: u32 = SYNC_PROTOCOL_V2;

/// 单批变更数量上限。
pub const MAX_CHANGES_PER_BATCH: usize = 1_000;
/// 单条标题最大字节数。
pub const MAX_TITLE_BYTES: usize = 64 * 1024;
/// 单条变更最多携带的标签数量。
pub const MAX_TAGS: usize = 4_096;
/// 单个标签名最大字节数。
pub const MAX_TAG_BYTES: usize = 1_024;
/// 单条附件相对路径最大字节数。
pub const MAX_ATTACHMENT_PATH_BYTES: usize = 512;
/// 单条条目最多携带的附件数量。
pub const MAX_ATTACHMENTS_PER_ITEM: usize = 4_096;
/// 单批去重附件数量上限。
pub const MAX_ATTACHMENTS_PER_BATCH: usize = 2_048;
/// 单批去重附件总字节上限（256 MiB），超出整批拒绝，避免误传过大载荷。
pub const MAX_ATTACHMENT_BYTES_PER_BATCH: u64 = 256 * 1024 * 1024;
/// 单个标题冲突最多保留的原始标题数。
pub const MAX_TITLE_CONFLICT_PARTS: usize = 256;
/// 图库级配置同步使用的保留条目 ID。
pub(crate) const LIBRARY_ITEM_ID: &str = "__library__";
/// 精确清空操作在变更列表中的保留条目 ID；实际操作 ID 见操作体。
pub(crate) const PURGE_ITEM_ID: &str = "__purge__";
/// 单次清空操作可携带的精确条目 ID 上限。
pub const MAX_PURGE_IDS: usize = 10_000;
/// 增量同步的条目标量/集合字段名。
pub(crate) const SYNCED_FIELDS: &[&str] = &[
    "note",
    "rating",
    "read",
    "read_progress",
    "favorite",
    "status",
    "folders",
    "highlights",
    "image_notes",
    "video_notes",
    "inline_images",
    "cover",
    "cover_derived",
    "image_widths",
    "site_icon",
    "author_avatar",
    "bytes",
    "sha256",
    "reading_min",
    "excerpt",
    "author",
    "published_at",
    "source_url",
    "failed_images",
    "failed_images_dismissed",
    "template",
    "chat",
    "duration_ms",
    "platform",
    "media_url",
    "expected_bytes",
    "videos",
    "is_live_photo",
];

/// 远端库头：标识协议版本与图库身份。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLibrary {
    /// 协议版本，必须等于 [`SYNC_PROTOCOL`]。
    pub protocol: u32,
    /// 图库 ID，必须与本地 `library.json` 的 `id` 一致。
    pub library_id: String,
}

/// 单设备远端进度：批次成功发布后最后写入，供其他设备按需拉取缺失批次。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceProgress {
    /// 协议版本，必须等于 [`SYNC_PROTOCOL`]。
    pub protocol: u32,
    /// 图库 ID，必须与本地 `library.json` 的 `id` 一致。
    pub library_id: String,
    /// 提交设备 ID。
    pub device_id: String,
    /// 该设备已发布的最大批次序号。
    pub latest_seq: u64,
}

/// 条目附件引用：相对条目目录的路径 + 内容寻址信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRef {
    /// 相对条目目录的 `/` 分隔路径，例如 `files/original.png`。
    pub path: String,
    /// 文件内容 SHA-256（小写十六进制）。
    pub sha256: String,
    /// 文件字节数。
    pub bytes: u64,
}

/// 带基线版本的单字段变更。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange<T> {
    /// 写入后的字段值。
    pub value: T,
    /// 写入方看到的上一个基线版本戳；首次从无到有时为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 带独立冲突原稿的标题值。
///
/// `conflict` 为空时 `text` 就是用户原标题本身；`conflict` 非空时它逐项保存
/// 冲突双方的完整原稿（绝不从 `text` 字符串反解析，避免把用户恰好写成的
/// `【冲突】["A","B"]` 误判成系统冲突）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleValue {
    /// 可读展示文本。
    pub text: String,
    /// 结构化冲突原稿；普通标题为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<Vec<String>>,
}

impl TitleValue {
    /// 普通标题（无冲突结构）。
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            conflict: None,
        }
    }

    fn components(&self) -> Vec<String> {
        match &self.conflict {
            Some(parts) if !parts.is_empty() => parts.clone(),
            _ => vec![self.text.clone()],
        }
    }
}

/// 一条变更里可合并的元数据字段。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeFields {
    /// 标题。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<FieldChange<TitleValue>>,
    /// 标签集合（已归一化）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<FieldChange<Vec<String>>>,
    /// 回收站状态（RFC3339 删除时间或 `None`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<FieldChange<Option<String>>>,
    /// 其余白名单同步字段（note/rating/read/read_progress/favorite/status/
    /// folders/highlights/image_notes/video_notes），按字段独立记录差量。
    #[serde(flatten, default)]
    pub extra: std::collections::BTreeMap<String, FieldChange<serde_json::Value>>,
}

impl ChangeFields {
    /// 是否没有任何字段变化。
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.tags.is_none()
            && self.deleted_at.is_none()
            && self.extra.is_empty()
    }
}

/// 变更创建时写入方看到的条目基线版本指纹（用于判断删改并发）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeBase {
    /// 写入方基线的标题版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_version: Option<String>,
    /// 写入方基线的标签版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags_version: Option<String>,
    /// 写入方基线的回收站状态版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_version: Option<String>,
    /// 写入方其余同步字段的基线版本指纹。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: std::collections::BTreeMap<String, String>,
    /// 写入方本次变更附件路径的基线内容哈希（缺失表示写入方此前无该路径）。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub attachments: std::collections::BTreeMap<String, String>,
    /// 写入端提交本次更新时的全部原件引用，用来恢复本机已清空的条目。
    /// 缺省表示旧批次无法证明未变动原件的版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_attachments: Option<Vec<AttachmentRef>>,
}

/// 单条变更的载荷：新建（含完整元数据与附件引用）或增量更新。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ChangeBody {
    /// 新建条目：`item` 是 `item.json` 快照（已去除设备本地字段）。
    Create {
        /// 条目 `item.json` 快照。
        item: serde_json::Value,
        /// 附件清单。
        attachments: Vec<AttachmentRef>,
    },
    /// 更新条目字段与/或附件（附件按路径新增或替换，不传播删除）。
    Update {
        /// 字段变更。
        fields: ChangeFields,
        /// 写入方基线版本指纹。
        #[serde(default)]
        base: ChangeBase,
        /// 新增或内容变化的附件（空表示无附件变化）。
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<AttachmentRef>,
    },
    /// 图库级配置（文件夹结构与标签定义）。
    Library {
        /// 配置快照与删除的文件夹 ID（不传播本机缓存清理删除）。
        config: LibraryConfig,
    },
    /// 精确清空本次操作指定的一批条目 ID（协议 v2+）。
    Purge {
        /// 稳定清空操作 ID，与 `change_id` 一致，重试沿用同一值。
        operation_id: String,
        /// 本次清空的精确条目 ID 集；不含本次集合外的回收站条目。
        item_ids: Vec<String>,
    },
}

impl ChangeBody {
    /// 本次变更实际新增或替换的原件；同版恢复引用不是批次增量，不参与预算与传输。
    pub(super) fn changed_attachments(&self) -> &[AttachmentRef] {
        match self {
            Self::Create { attachments, .. } | Self::Update { attachments, .. } => attachments,
            Self::Library { .. } | Self::Purge { .. } => &[],
        }
    }

    /// 更新是否需要携带/处理同版原稿恢复引用：除纯移入回收站外的所有更新
    /// （含标题/标签/正文/配图编辑与恢复）都要携带同版完整引用，以便对端清空后
    /// 仍能找回当时正文与原图。旧批次没有该字段时仍按原有可核实范围处理。
    pub(super) fn needs_recovery_refs(&self) -> bool {
        match self {
            Self::Create { .. } => true,
            Self::Update {
                fields, attachments, ..
            } => {
                let deletion_only = attachments.is_empty()
                    && fields.title.is_none()
                    && fields.tags.is_none()
                    && fields.extra.is_empty()
                    && fields
                        .deleted_at
                        .as_ref()
                        .is_some_and(|deleted| deleted.value.is_some());
                !deletion_only
            }
            Self::Library { .. } | Self::Purge { .. } => false,
        }
    }
}

/// 图库级配置同步载荷。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryConfig {
    /// 当前文件夹结构（FolderRecord JSON 列表）。
    #[serde(default)]
    pub folders: Vec<serde_json::Value>,
    /// 本次显式删除的文件夹 ID。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_folders: Vec<String>,
    /// 剪藏空间标签定义。
    #[serde(default)]
    pub clip_tags: Vec<String>,
    /// 图库空间标签定义。
    #[serde(default)]
    pub gallery_tags: Vec<String>,
    /// 标签样式（tag -> TagStyleRecord JSON）。
    #[serde(default)]
    pub tag_styles: serde_json::Value,
    /// 写入方已同步的标签集合。缺省表示旧批次携带的完整标签快照。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_base: Option<LibraryTagBase>,
}

/// 计算图库标签成员变更所用的两个独立作用域。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryTagBase {
    /// 已同步的剪藏标签。
    pub clip_tags: Vec<String>,
    /// 已同步的图库标签。
    pub gallery_tags: Vec<String>,
}

impl LibraryConfig {
    /// 将标签列表（及旧基线标签集合）规范为去重排序的稳定顺序。
    ///
    /// 标签成员关系本身是集合语义；仅因夹具/旧库顺序不同就参与 `PartialEq`
    /// 会导致 `record_library_change`/`pending_library_change` 反复生成配置批次。
    pub(crate) fn normalize_tag_lists(&mut self) {
        self.clip_tags = normalize_tags(&self.clip_tags);
        self.gallery_tags = normalize_tags(&self.gallery_tags);
        if let Some(base) = &mut self.tag_base {
            base.clip_tags = normalize_tags(&base.clip_tags);
            base.gallery_tags = normalize_tags(&base.gallery_tags);
        }
    }

    pub(crate) fn mark_tag_base(&mut self, baseline: Option<&Self>) {
        self.tag_base = Some(baseline.map_or_else(
            LibraryTagBase::default,
            |base| LibraryTagBase {
                clip_tags: normalize_tags(&base.clip_tags),
                gallery_tags: normalize_tags(&base.gallery_tags),
            },
        ));
    }

    /// 合并已经发布的标签改动。其他设备未看见的标签不能被旧整表误当成删除。
    pub(crate) fn accepted_config(&self, baseline: &Self) -> Result<Self> {
        let mut accepted = self.clone();
        if let Some(before) = accepted.tag_base.take() {
            accepted.clip_tags =
                apply_tag_delta(&baseline.clip_tags, &before.clip_tags, &self.clip_tags)?;
            accepted.gallery_tags =
                apply_tag_delta(&baseline.gallery_tags, &before.gallery_tags, &self.gallery_tags)?;
        }
        // 旧批次（无 tag_base）也可能携带未排序标签；同步到本机前先稳定归一化，
        // 避免本地应用后与基线比较反复产生 Library 回声批次。
        accepted.normalize_tag_lists();
        Ok(accepted)
    }
}

/// 将 before→after 的新增与删除叠加到接收方集合，保持稳定顺序。
pub(crate) fn apply_tag_delta(
    target: &[String],
    before: &[String],
    after: &[String],
) -> Result<Vec<String>> {
    let before: BTreeSet<_> = normalize_tags(before).into_iter().collect();
    let after: BTreeSet<_> = normalize_tags(after).into_iter().collect();
    let mut merged: BTreeSet<_> = normalize_tags(target).into_iter().collect();
    for removed in before.difference(&after) {
        merged.remove(removed);
    }
    merged.extend(after.difference(&before).cloned());
    let merged: Vec<_> = merged.into_iter().collect();
    validate_tags(&merged)?;
    Ok(merged)
}

/// 一条可独立合并的条目变更。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncChange {
    /// 全局唯一版本戳，格式 `<device_id>-<device_version>`。
    pub change_id: String,
    /// 目标条目 ID。
    pub item_id: String,
    /// 写入设备的本地递增版本号。
    pub device_version: u64,
    /// 载荷。
    #[serde(flatten)]
    pub body: ChangeBody,
}

/// 单个设备的一批提交：文件位于远端 `batches/<device_id>/<seq>.json`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteBatch {
    /// 协议版本。
    pub protocol: u32,
    /// 图库 ID。
    pub library_id: String,
    /// 提交设备 ID。
    pub device_id: String,
    /// 该设备独立递增的批次序号（从 1 开始）。
    pub seq: u64,
    /// 变更列表。
    pub changes: Vec<SyncChange>,
}

/// 校验设备 ID：只允许安全字符，避免作为远端目录名越界。
pub(crate) fn validate_device_id(device_id: &str) -> Result<()> {
    if device_id.is_empty() || device_id.len() > 64 {
        return Err(CoreError::Corrupt("同步设备 ID 长度非法".to_string()));
    }
    if !device_id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(CoreError::Corrupt("同步设备 ID 含非法字符".to_string()));
    }
    Ok(())
}

/// 校验图库 ID：只允许安全字符，且不能为空。
pub(crate) fn validate_library_id(library_id: &str) -> Result<()> {
    if library_id.is_empty() || library_id.len() > 128 {
        return Err(CoreError::Corrupt("图库 ID 长度非法".to_string()));
    }
    if !library_id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(CoreError::Corrupt("图库 ID 含非法字符".to_string()));
    }
    Ok(())
}

/// 校验条目 ID：不能含路径分隔符或视为目录名的特殊值。
pub(crate) fn validate_item_id(item_id: &str) -> Result<()> {
    if item_id.is_empty() || item_id.len() > 128 {
        return Err(CoreError::Corrupt("条目 ID 长度非法".to_string()));
    }
    if !item_id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(CoreError::Corrupt("条目 ID 含非法字符".to_string()));
    }
    Ok(())
}

/// 校验版本戳/base_version 文本。
pub(crate) fn validate_stamp(stamp: &str) -> Result<()> {
    if stamp.is_empty() || stamp.len() > 200 {
        return Err(CoreError::Corrupt("版本戳长度非法".to_string()));
    }
    if !stamp.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'(' | b')')
    }) {
        return Err(CoreError::Corrupt("版本戳含非法字符".to_string()));
    }
    Ok(())
}

/// 校验小写 SHA-256 十六进制串。
pub(crate) fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(CoreError::Corrupt(format!("SHA-256 格式非法：{value}")));
    }
    Ok(())
}

/// 校验条目内附件相对路径，拒绝绝对路径、`..`、反斜杠与保留文件。
pub(crate) fn validate_attachment_path(path: &str) -> Result<()> {
    if path.is_empty() || path.len() > MAX_ATTACHMENT_PATH_BYTES {
        return Err(CoreError::Corrupt("附件路径长度非法".to_string()));
    }
    if path.ends_with('/') || path.contains('\\') || path.contains('\0') {
        return Err(CoreError::Corrupt(format!("附件路径非法：{path}")));
    }
    if path.starts_with('/') || has_windows_drive_prefix(path) {
        return Err(CoreError::Corrupt(format!("附件路径越界：{path}")));
    }
    let parsed = Path::new(path);
    if !parsed.is_relative() {
        return Err(CoreError::Corrupt(format!("附件路径越界：{path}")));
    }
    for component in parsed.components() {
        match component {
            Component::Normal(part) => {
                if part.is_empty() {
                    return Err(CoreError::Corrupt(format!("附件路径非法：{path}")));
                }
            }
            _ => return Err(CoreError::Corrupt(format!("附件路径越界：{path}"))),
        }
    }
    if path == "item.json" || path.starts_with(".fullfold/") || path.starts_with(".tuxia/") {
        return Err(CoreError::Corrupt(format!("附件路径保留：{path}")));
    }
    Ok(())
}

/// 本机是否支持该同步协议版本。
pub(crate) fn protocol_supported(protocol: u32) -> bool {
    protocol == SYNC_PROTOCOL
}

/// 校验远端库头：协议版本过高/与本机图库版本不一致、图库身份不一致都拒绝。
pub(crate) fn validate_remote_library(
    header: &RemoteLibrary,
    library_id: &str,
    expected_protocol: u32,
) -> Result<()> {
    validate_library_id(library_id)?;
    if !protocol_supported(expected_protocol) {
        return Err(CoreError::Unsupported(format!(
            "不支持的本地同步协议版本：{expected_protocol}"
        )));
    }
    if header.protocol > SYNC_PROTOCOL_LATEST {
        return Err(CoreError::Unsupported(format!(
            "远端同步协议版本过高：{}（本机支持 {}..={}）",
            header.protocol, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST
        )));
    }
    if !protocol_supported(header.protocol) {
        return Err(CoreError::Unsupported(format!(
            "不支持的同步协议版本：{}",
            header.protocol
        )));
    }
    if header.protocol != expected_protocol {
        return Err(CoreError::Unsupported(format!(
            "远端图库协议版本 {} 与本机图库版本 {} 不一致，已拒绝混用",
            header.protocol, expected_protocol
        )));
    }
    validate_library_id(&header.library_id)?;
    if header.library_id != library_id {
        return Err(CoreError::Unsupported(format!(
            "远端图库身份不一致：远端 {}，本地 {}",
            header.library_id, library_id
        )));
    }
    Ok(())
}

/// 校验单设备远端进度：协议版本、库身份、设备身份与序号范围。
pub(crate) fn validate_device_progress(
    progress: &DeviceProgress,
    expected_device_id: &str,
    library_id: &str,
    expected_protocol: u32,
) -> Result<()> {
    if progress.protocol > SYNC_PROTOCOL_LATEST {
        return Err(CoreError::Unsupported(format!(
            "设备进度同步协议版本过高：{}（本机支持 {}..={}）",
            progress.protocol, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST
        )));
    }
    if !protocol_supported(progress.protocol) {
        return Err(CoreError::Unsupported(format!(
            "不支持的设备进度协议版本：{}",
            progress.protocol
        )));
    }
    if progress.protocol != expected_protocol {
        return Err(CoreError::Unsupported(format!(
            "设备进度协议版本 {} 与本机图库版本 {} 不一致，已拒绝混用",
            progress.protocol, expected_protocol
        )));
    }
    validate_library_id(&progress.library_id)?;
    if progress.library_id != library_id {
        return Err(CoreError::Unsupported(format!(
            "设备进度图库身份不一致：{} vs {}",
            progress.library_id, library_id
        )));
    }
    validate_device_id(&progress.device_id)?;
    if progress.device_id != expected_device_id {
        return Err(CoreError::Corrupt(format!(
            "设备进度身份不一致：路径 {}，内容 {}",
            expected_device_id, progress.device_id
        )));
    }
    if progress.latest_seq == 0 {
        return Err(CoreError::Corrupt("设备进度序号必须从 1 开始".to_string()));
    }
    Ok(())
}

/// 校验单条变更的字段与边界。
pub(crate) fn validate_change(change: &SyncChange) -> Result<()> {
    if change.item_id == LIBRARY_ITEM_ID {
        if !matches!(change.body, ChangeBody::Library { .. }) {
            return Err(CoreError::Corrupt(
                "图库配置保留 ID 只能携带 Library 变更".to_string(),
            ));
        }
    } else if change.item_id == PURGE_ITEM_ID {
        if !matches!(change.body, ChangeBody::Purge { .. }) {
            return Err(CoreError::Corrupt(
                "清空保留 ID 只能携带 Purge 变更".to_string(),
            ));
        }
    } else if matches!(
        change.body,
        ChangeBody::Library { .. } | ChangeBody::Purge { .. }
    ) {
        return Err(CoreError::Corrupt(
            "Library/Purge 变更必须使用各自保留 ID".to_string(),
        ));
    }
    validate_item_id(&change.item_id)?;
    validate_stamp(&change.change_id)?;
    if change.device_version == 0 {
        return Err(CoreError::Corrupt("设备版本号必须从 1 开始".to_string()));
    }
    match &change.body {
        ChangeBody::Create { item, attachments } => {
            if attachments.len() > MAX_ATTACHMENTS_PER_ITEM {
                return Err(CoreError::Corrupt("附件数量超过上限".to_string()));
            }
            let parsed: ItemJson = serde_json::from_value(item.clone())
                .map_err(|error| CoreError::Corrupt(format!("条目快照无法解析：{error}")))?;
            if parsed.schema_version > MAX_ITEM_SCHEMA_VERSION {
                return Err(CoreError::Unsupported(format!(
                    "条目 schema_version={} 高于本机支持的 {}",
                    parsed.schema_version, MAX_ITEM_SCHEMA_VERSION
                )));
            }
            if parsed.id != change.item_id {
                return Err(CoreError::Corrupt(format!(
                    "变更条目 ID 不一致：{} vs {}",
                    parsed.id, change.item_id
                )));
            }
            if rfc3339_to_ms(&parsed.added_at).is_none() {
                return Err(CoreError::Corrupt("条目 added_at 非法".to_string()));
            }
            let mut seen_paths = HashSet::new();
            for attachment in attachments {
                validate_attachment_path(&attachment.path)?;
                validate_sha256(&attachment.sha256)?;
                if !seen_paths.insert(attachment.path.clone()) {
                    return Err(CoreError::Corrupt(format!(
                        "附件路径重复：{}",
                        attachment.path
                    )));
                }
            }
        }
        ChangeBody::Update {
            fields,
            base,
            attachments,
        } => {
            if fields.is_empty() && attachments.is_empty() {
                return Err(CoreError::Corrupt("更新变更没有任何字段或附件".to_string()));
            }
            validate_base(&base.title_version)?;
            validate_base(&base.tags_version)?;
            validate_base(&base.deleted_version)?;
            for stamp in base.fields.values() {
                validate_stamp(stamp)?;
            }
            for (path, sha256) in &base.attachments {
                validate_attachment_path(path)?;
                validate_sha256(sha256)?;
            }
            if let Some(title) = &fields.title {
                validate_title(&title.value)?;
                validate_base(&title.base_version)?;
            }
            if let Some(tags) = &fields.tags {
                validate_tags(&tags.value)?;
                validate_base(&tags.base_version)?;
            }
            if let Some(deleted) = &fields.deleted_at {
                if let Some(at) = &deleted.value
                    && rfc3339_to_ms(at).is_none()
                {
                    return Err(CoreError::Corrupt("deleted_at 时间格式非法".to_string()));
                }
                validate_base(&deleted.base_version)?;
            }
            for (key, change) in &fields.extra {
                validate_synced_field(key, &change.value)?;
                validate_base(&change.base_version)?;
            }
            validate_update_attachments(attachments)?;
            if let Some(recovery) = &base.recovery_attachments {
                validate_update_attachments(recovery)?;
                let references: std::collections::BTreeMap<_, _> = recovery
                    .iter()
                    .map(|file| (file.path.as_str(), file))
                    .collect();
                if attachments
                    .iter()
                    .any(|file| references.get(file.path.as_str()) != Some(&file))
                {
                    return Err(CoreError::Corrupt("更新附件与恢复清单不一致".into()));
                }
            }
        }
        ChangeBody::Library { config } => {
            validate_library_config(config)?;
        }
        ChangeBody::Purge {
            operation_id,
            item_ids,
        } => {
            validate_stamp(operation_id)?;
            if operation_id != &change.change_id {
                return Err(CoreError::Corrupt(
                    "清空操作标识必须与变更版本戳一致".to_string(),
                ));
            }
            if item_ids.is_empty() || item_ids.len() > MAX_PURGE_IDS {
                return Err(CoreError::Corrupt("清空条目 ID 集数量非法".to_string()));
            }
            let mut seen = HashSet::new();
            for item_id in item_ids {
                validate_item_id(item_id)?;
                if item_id == LIBRARY_ITEM_ID || item_id == PURGE_ITEM_ID {
                    return Err(CoreError::Corrupt(format!(
                        "清空条目 ID 非法：{item_id}"
                    )));
                }
                if !seen.insert(item_id) {
                    return Err(CoreError::Corrupt(format!(
                        "清空条目 ID 集重复：{item_id}"
                    )));
                }
            }
        }
    }
    Ok(())
}

fn validate_update_attachments(attachments: &[AttachmentRef]) -> Result<()> {
    if attachments.len() > MAX_ATTACHMENTS_PER_ITEM {
        return Err(CoreError::Corrupt("附件数量超过上限".to_string()));
    }
    let mut seen_paths = HashSet::new();
    for attachment in attachments {
        validate_attachment_path(&attachment.path)?;
        validate_sha256(&attachment.sha256)?;
        if !seen_paths.insert(attachment.path.clone()) {
            return Err(CoreError::Corrupt(format!(
                "附件路径重复：{}",
                attachment.path
            )));
        }
    }
    Ok(())
}

fn validate_synced_field(key: &str, value: &serde_json::Value) -> Result<()> {
    if !SYNCED_FIELDS.contains(&key) {
        return Err(CoreError::Corrupt(format!("不支持的同步字段：{key}")));
    }
    let bad = |detail: &str| CoreError::Corrupt(format!("同步字段 {key} 非法：{detail}"));
    match key {
        "note" => {
            let note = value.as_str().ok_or_else(|| bad("应为字符串"))?;
            if note.len() > MAX_TITLE_BYTES * 16 {
                return Err(bad("备注过长"));
            }
        }
        "rating" => {
            let rating = value.as_u64().ok_or_else(|| bad("应为整数"))?;
            if rating > 5 {
                return Err(bad("评分超出 0..=5"));
            }
        }
        "read" | "favorite" => {
            if !value.is_boolean() {
                return Err(bad("应为布尔值"));
            }
        }
        "read_progress" => {
            let progress = value.as_f64().ok_or_else(|| bad("应为数字"))?;
            if !progress.is_finite() || !(0.0..=1.0).contains(&progress) {
                return Err(bad("阅读进度应在 0..=1"));
            }
        }
        "status" => match value.as_str() {
            Some("inbox" | "filed" | "archived") => {}
            _ => return Err(bad("状态值未知")),
        },
        "folders" => {
            let folders: Vec<String> =
                serde_json::from_value(value.clone()).map_err(|_| bad("应为文件夹 ID 数组"))?;
            if folders.len() > MAX_TAGS {
                return Err(bad("文件夹归属过多"));
            }
            for folder in &folders {
                validate_item_id(folder)?;
            }
        }
        "highlights" => {
            let items: Vec<crate::api::Highlight> =
                serde_json::from_value(value.clone()).map_err(|_| bad("高亮结构非法"))?;
            if items.len() > MAX_TAGS * 16 {
                return Err(bad("高亮数量过多"));
            }
        }
        "image_notes" => {
            let items: Vec<crate::api::ImageNote> =
                serde_json::from_value(value.clone()).map_err(|_| bad("图片标注结构非法"))?;
            if items.len() > MAX_TAGS * 16 {
                return Err(bad("图片标注数量过多"));
            }
        }
        "video_notes" => {
            let items: Vec<crate::api::VideoNote> =
                serde_json::from_value(value.clone()).map_err(|_| bad("视频笔记结构非法"))?;
            if items.len() > MAX_TAGS * 16 {
                return Err(bad("视频笔记数量过多"));
            }
        }
        "inline_images" => {
            let items: Vec<crate::model::ItemInlineImage> =
                serde_json::from_value(value.clone()).map_err(|_| bad("正文配图清单结构非法"))?;
            if items.len() > MAX_ATTACHMENTS_PER_ITEM {
                return Err(bad("正文配图数量过多"));
            }
            for image in items {
                validate_attachment_path(&image.path)?;
            }
        }
        "cover" | "site_icon" | "author_avatar" | "platform" | "media_url" => {
            let text: Option<String> =
                serde_json::from_value(value.clone()).map_err(|_| bad("应为字符串或空"))?;
            if let Some(text) = text {
                if text.len() > MAX_ATTACHMENT_PATH_BYTES && key != "platform" && key != "media_url"
                {
                    return Err(bad("路径过长"));
                }
                if text.len() > MAX_TITLE_BYTES * 16 {
                    return Err(bad("字段过长"));
                }
            }
        }
        "cover_derived" | "failed_images_dismissed" | "is_live_photo" => {
            serde_json::from_value::<bool>(value.clone()).map_err(|_| bad("应为布尔值"))?;
        }
        "image_widths" => {
            let widths: std::collections::BTreeMap<String, u8> =
                serde_json::from_value(value.clone()).map_err(|_| bad("图片宽度表非法"))?;
            if widths.len() > MAX_ATTACHMENTS_PER_ITEM {
                return Err(bad("图片宽度表过大"));
            }
            for (path, width) in widths {
                validate_attachment_path(&path)?;
                if !(25..=100).contains(&width) {
                    return Err(bad("图片宽度超出范围"));
                }
            }
        }
        "bytes" | "duration_ms" => {
            serde_json::from_value::<u64>(value.clone()).map_err(|_| bad("应为非负整数"))?;
        }
        "reading_min" => {
            let minutes: u32 =
                serde_json::from_value(value.clone()).map_err(|_| bad("应为非负整数"))?;
            if minutes > 1_000_000 {
                return Err(bad("预计阅读时长过大"));
            }
        }
        "sha256" => {
            let text: String =
                serde_json::from_value(value.clone()).map_err(|_| bad("应为字符串"))?;
            validate_sha256(&text)?;
        }
        "excerpt" | "author" | "published_at" | "source_url" => {
            let text: Option<String> =
                serde_json::from_value(value.clone()).map_err(|_| bad("应为字符串或空"))?;
            if text.is_some_and(|text| text.len() > MAX_TITLE_BYTES * 16) {
                return Err(bad("字段过长"));
            }
        }
        "failed_images" => {
            let items: Vec<String> =
                serde_json::from_value(value.clone()).map_err(|_| bad("失败图片列表非法"))?;
            if items.len() > MAX_ATTACHMENTS_PER_ITEM {
                return Err(bad("失败图片数量过多"));
            }
        }
        "template" => {
            serde_json::from_value::<Option<crate::template::ClipTemplate>>(value.clone())
                .map_err(|_| bad("模板结构非法"))?;
        }
        "chat" => {
            serde_json::from_value::<Option<crate::chat::ChatArchive>>(value.clone())
                .map_err(|_| bad("对话归档结构非法"))?;
        }
        "expected_bytes" => {
            serde_json::from_value::<Option<u64>>(value.clone())
                .map_err(|_| bad("应为非负整数或空"))?;
        }
        "videos" => {
            let items: Vec<crate::api::ItemVideo> =
                serde_json::from_value(value.clone()).map_err(|_| bad("视频列表结构非法"))?;
            if items.len() > MAX_ATTACHMENTS_PER_ITEM {
                return Err(bad("视频数量过多"));
            }
        }
        _ => return Err(bad("未知字段")),
    }
    Ok(())
}

fn validate_library_config(config: &LibraryConfig) -> Result<()> {
    if config.folders.len() > 10_000 || config.deleted_folders.len() > 10_000 {
        return Err(CoreError::Corrupt("图库文件夹数量超过上限".to_string()));
    }
    for folder in &config.folders {
        let parsed: crate::model::FolderRecord = serde_json::from_value(folder.clone())
            .map_err(|error| CoreError::Corrupt(format!("文件夹结构非法：{error}")))?;
        validate_item_id(&parsed.id)?;
        if let Some(parent) = &parsed.parent {
            validate_item_id(parent)?;
        }
    }
    for deleted in &config.deleted_folders {
        validate_item_id(deleted)?;
    }
    validate_tags(&config.clip_tags)?;
    validate_tags(&config.gallery_tags)?;
    if let Some(base) = &config.tag_base {
        validate_tags(&base.clip_tags)?;
        validate_tags(&base.gallery_tags)?;
    }
    if !config.tag_styles.is_object() && !config.tag_styles.is_null() {
        return Err(CoreError::Corrupt("标签样式应为对象".to_string()));
    }
    Ok(())
}

fn validate_base(base: &Option<String>) -> Result<()> {
    if let Some(stamp) = base {
        validate_stamp(stamp)?;
    }
    Ok(())
}

fn validate_title(title: &TitleValue) -> Result<()> {
    if title.text.len() > MAX_TITLE_BYTES {
        return Err(CoreError::Corrupt("标题超过长度上限".to_string()));
    }
    if let Some(parts) = &title.conflict {
        if parts.is_empty() || parts.len() > MAX_TITLE_CONFLICT_PARTS {
            return Err(CoreError::Corrupt("标题冲突原稿数量非法".to_string()));
        }
        for part in parts {
            if part.len() > MAX_TITLE_BYTES {
                return Err(CoreError::Corrupt("标题冲突原稿超过长度上限".to_string()));
            }
        }
    }
    Ok(())
}

fn validate_tags(tags: &[String]) -> Result<()> {
    if tags.len() > MAX_TAGS {
        return Err(CoreError::Corrupt("标签数量超过上限".to_string()));
    }
    for tag in tags {
        if tag.len() > MAX_TAG_BYTES {
            return Err(CoreError::Corrupt("标签长度超过上限".to_string()));
        }
    }
    Ok(())
}

/// 校验整批：协议、库身份、设备、序号、变更数量与每条变更。
pub(crate) fn validate_batch(
    batch: &RemoteBatch,
    expected_device_id: &str,
    expected_seq: u64,
    library_id: &str,
    expected_protocol: u32,
) -> Result<()> {
    if !protocol_supported(expected_protocol) {
        return Err(CoreError::Unsupported(format!(
            "不支持的本地同步协议版本：{expected_protocol}"
        )));
    }
    if batch.protocol > SYNC_PROTOCOL_LATEST {
        return Err(CoreError::Unsupported(format!(
            "批次同步协议版本过高：{}（本机支持 {}..={}）",
            batch.protocol, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST
        )));
    }
    if !protocol_supported(batch.protocol) {
        return Err(CoreError::Unsupported(format!(
            "不支持的批次协议版本：{}",
            batch.protocol
        )));
    }
    if batch.protocol != expected_protocol {
        return Err(CoreError::Unsupported(format!(
            "批次协议版本 {} 与本机图库版本 {} 不一致，已拒绝混用",
            batch.protocol, expected_protocol
        )));
    }
    validate_library_id(&batch.library_id)?;
    if batch.library_id != library_id {
        return Err(CoreError::Unsupported(format!(
            "批次图库身份不一致：{} vs {}",
            batch.library_id, library_id
        )));
    }
    validate_device_id(&batch.device_id)?;
    if batch.device_id != expected_device_id {
        return Err(CoreError::Corrupt(format!(
            "批次设备不一致：路径 {}，内容 {}",
            expected_device_id, batch.device_id
        )));
    }
    if batch.seq != expected_seq || batch.seq == 0 {
        return Err(CoreError::Corrupt(format!(
            "批次序号不一致：期望 {}，内容 {}",
            expected_seq, batch.seq
        )));
    }
    if batch.changes.is_empty() || batch.changes.len() > MAX_CHANGES_PER_BATCH {
        return Err(CoreError::Corrupt("批次变更数量非法".to_string()));
    }
    let mut seen_ids = HashSet::new();
    for change in &batch.changes {
        validate_change(change)?;
        if !seen_ids.insert(change.change_id.clone()) {
            return Err(CoreError::Corrupt(format!(
                "批次内变更版本戳重复：{}",
                change.change_id
            )));
        }
    }
    validate_attachment_budget(&batch.changes)
}

/// 单批附件预算（数量与去重后总字节）；协议默认值只在 [`Self::protocol`] 定义一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AttachmentBudget {
    pub(crate) max_attachments: usize,
    pub(crate) max_bytes: u64,
}

impl AttachmentBudget {
    pub(crate) fn protocol() -> Self {
        Self {
            max_attachments: MAX_ATTACHMENTS_PER_BATCH,
            max_bytes: MAX_ATTACHMENT_BYTES_PER_BATCH,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_limits(max_attachments: usize, max_bytes: u64) -> Self {
        Self {
            max_attachments,
            max_bytes,
        }
    }
}

#[derive(Debug)]
pub(crate) enum BudgetExceeded {
    Attachments { next: usize, max: usize },
    Bytes { next: u64, max: u64 },
}

impl BudgetExceeded {
    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Attachments { next, max } => format!("附件数量 {next} > {max}"),
            Self::Bytes { next, max } => format!("附件总字节 {next} > {max}"),
        }
    }
}

/// 增量附件预算累加器：组批与整批校验共用同一套去重与字节计算。
#[derive(Debug)]
pub(crate) struct AttachmentBudgetAcc {
    budget: AttachmentBudget,
    seen: BTreeSet<String>,
    total_bytes: u64,
}

impl AttachmentBudgetAcc {
    pub(crate) fn new(budget: AttachmentBudget) -> Self {
        Self {
            budget,
            seen: BTreeSet::new(),
            total_bytes: 0,
        }
    }

    /// 尝试把一条变更纳入当前批次；能容纳则就地累计并返回 `Ok`，否则不改变状态。
    pub(crate) fn try_add(
        &mut self,
        change: &SyncChange,
    ) -> std::result::Result<(), BudgetExceeded> {
        let mut extra_count = 0usize;
        let mut extra_bytes = 0u64;
        let attachments = change.body.changed_attachments();
        {
            let mut local_seen: BTreeSet<&str> = BTreeSet::new();
            for attachment in attachments {
                if self.seen.contains(&attachment.sha256)
                    || !local_seen.insert(attachment.sha256.as_str())
                {
                    continue;
                }
                extra_count += 1;
                extra_bytes = extra_bytes.saturating_add(attachment.bytes);
            }
        }
        let next_count = self.seen.len().saturating_add(extra_count);
        if next_count > self.budget.max_attachments {
            return Err(BudgetExceeded::Attachments {
                next: next_count,
                max: self.budget.max_attachments,
            });
        }
        let next_bytes = self.total_bytes.saturating_add(extra_bytes);
        if next_bytes > self.budget.max_bytes {
            return Err(BudgetExceeded::Bytes {
                next: next_bytes,
                max: self.budget.max_bytes,
            });
        }
        for attachment in attachments {
            if self.seen.insert(attachment.sha256.clone()) {
                self.total_bytes = self.total_bytes.saturating_add(attachment.bytes);
            }
        }
        Ok(())
    }
}

/// 预检整批去重附件的数量与总字节预算；在读取任何附件内容前拒绝超限批次。
pub(crate) fn validate_attachment_budget(changes: &[SyncChange]) -> Result<()> {
    let mut acc = AttachmentBudgetAcc::new(AttachmentBudget::protocol());
    for change in changes {
        if let Err(exceeded) = acc.try_add(change) {
            let label = match exceeded {
                BudgetExceeded::Attachments { .. } => "附件数量超过上限",
                BudgetExceeded::Bytes { .. } => "附件总字节超过上限",
            };
            return Err(CoreError::Unsupported(format!(
                "批次{label}：{}",
                exceeded.detail()
            )));
        }
    }
    Ok(())
}

const TITLE_CONFLICT_PREFIX: &str = "【冲突】";
const TITLE_CONFLICT_SEP: &str = " ／ ";

/// 结构化标题合并：只使用 `conflict` 独立原稿数据，不解析 `text` 字符串内容。
pub fn merge_title_values(a: &TitleValue, b: &TitleValue) -> TitleValue {
    if a.text == b.text && a.conflict == b.conflict {
        return a.clone();
    }
    let mut parts = BTreeSet::new();
    for part in a.components().into_iter().chain(b.components()) {
        parts.insert(part);
    }
    if parts.len() == 1 {
        return TitleValue::plain(parts.into_iter().next().unwrap_or_default());
    }
    let list: Vec<String> = parts.into_iter().collect();
    TitleValue {
        text: format!("{TITLE_CONFLICT_PREFIX}{}", list.join(TITLE_CONFLICT_SEP)),
        conflict: Some(list),
    }
}

/// 纯文本标题冲突合并：返回可读展示文本（结构化原稿请用 [`merge_title_values`]）。
///
/// 输入按普通标题原样保留，不做前缀/分隔符解析；结果确定性且可交换。
pub fn merge_title_conflict(a: &str, b: &str) -> String {
    merge_title_values(&TitleValue::plain(a), &TitleValue::plain(b)).text
}

/// 标签冲突合并：并集去重并按规范排序，双方标签都不丢失。
pub fn merge_tags_conflict(a: &[String], b: &[String]) -> Vec<String> {
    normalize_tags(a.iter().chain(b.iter()))
}

/// 回收站状态冲突合并：双方不一致时保留可读内容（不删除，返回 `None`）。
pub fn merge_deleted_conflict(a: &Option<String>, b: &Option<String>) -> Option<String> {
    match (a, b) {
        // 双方都已删除：删除优先且取确定性的最早时间戳，避免两端时间不同把条目复活。
        (Some(left), Some(right)) => Some(if left <= right {
            left.clone()
        } else {
            right.clone()
        }),
        // 删除与编辑冲突保留可编辑的一侧，由正文/附件冲突副本保全稿件。
        (Some(_), None) | (None, Some(_)) => None,
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_conflict_merge_is_commutative_and_idempotent() {
        let a = TitleValue::plain("甲标题");
        let b = TitleValue::plain("乙标题");
        let ab = merge_title_values(&a, &b);
        let ba = merge_title_values(&b, &a);
        assert_eq!(ab, ba);
        assert!(ab.text.contains("甲标题") && ab.text.contains("乙标题"));
        assert_eq!(merge_title_values(&ab, &b), ab);
        assert_eq!(
            merge_title_values(&ab, &TitleValue::plain("丙标题")),
            merge_title_values(&TitleValue::plain("丙标题"), &ab)
        );
        assert!(
            merge_title_values(&ab, &TitleValue::plain("丙标题"))
                .text
                .contains("甲标题")
        );
    }

    #[test]
    fn title_conflict_preserves_text_with_separator_prefix_and_literal_json_shape() {
        let tricky = "【冲突】用户 ／ 原题";
        let literal = "【冲突】[\"A\",\"B\"]";
        let tricky_value = TitleValue::plain(tricky);
        let literal_value = TitleValue::plain(literal);
        let merged = merge_title_values(&tricky_value, &TitleValue::plain("另一 ／ 标题"));
        assert!(
            merged.text.contains(tricky),
            "完整原稿不能被拆词丢弃：{}",
            merged.text
        );
        assert!(merged.text.contains("另一 ／ 标题"));
        let parts = merged.conflict.clone().expect("应有结构化冲突原稿");
        assert!(parts.contains(&tricky.to_string()));
        assert!(parts.contains(&"另一 ／ 标题".to_string()));
        assert_eq!(merge_title_values(&merged, &tricky_value), merged);
        assert_eq!(merge_title_values(&tricky_value, &merged), merged);

        let with_literal = merge_title_values(&literal_value, &TitleValue::plain("另一标题"));
        assert!(
            with_literal.text.contains(literal),
            "字面标题不能被当作冲突数组解析"
        );
        let literal_parts = with_literal.conflict.clone().unwrap();
        assert!(literal_parts.contains(&literal.to_string()));
        assert!(literal_parts.contains(&"另一标题".to_string()));
        assert!(!literal_parts.contains(&"A".to_string()));
        assert!(!literal_parts.contains(&"B".to_string()));
    }

    #[test]
    fn attachment_budget_rejects_too_many_or_too_large() {
        let make_change = |attachments: Vec<AttachmentRef>| SyncChange {
            change_id: "dev_a-1".to_string(),
            item_id: "cap_a".to_string(),
            device_version: 1,
            body: ChangeBody::Create {
                item: serde_json::Value::Null,
                attachments,
            },
        };
        let too_large = make_change(vec![AttachmentRef {
            path: "files/original.png".to_string(),
            sha256: "a".repeat(64),
            bytes: MAX_ATTACHMENT_BYTES_PER_BATCH + 1,
        }]);
        let err = validate_attachment_budget(&[too_large])
            .unwrap_err()
            .to_string();
        assert!(err.contains("总字节超过上限"), "{err}");

        let many: Vec<AttachmentRef> = (0..=MAX_ATTACHMENTS_PER_BATCH)
            .map(|index| AttachmentRef {
                path: format!("files/{index}.png"),
                sha256: format!("{index:064x}"),
                bytes: 1,
            })
            .collect();
        let err = validate_attachment_budget(&[make_change(many)])
            .unwrap_err()
            .to_string();
        assert!(err.contains("附件数量超过上限"), "{err}");
    }

    #[test]
    fn path_validation_rejects_traversal_and_reserved() {
        assert!(validate_attachment_path("files/original.png").is_ok());
        for bad in [
            "../escape",
            "files/../../escape",
            "/abs/path",
            "C:/tmp/x",
            "files\\x.png",
            "item.json",
            ".fullfold/x",
            "",
        ] {
            assert!(validate_attachment_path(bad).is_err(), "{bad} 应被拒绝");
        }
    }
}
