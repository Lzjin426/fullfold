//! 磁盘上的真相源格式：`item.json` 与 `.fullfold/library.json`。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::api::{
    CoreError, Folder, FolderId, Highlight, ImageNote, InlineImage, Item, ItemId, ItemKind,
    ItemStatus, ItemVideo, Result, ScopeFilter, VideoNote,
};
use crate::icon_style::{
    deserialize_icon_opt, IconSpec, TagStyleRecord, migrate_tag_styles,
};
use crate::template::ClipTemplate;
use crate::util::{atomic_write_json, ms_to_rfc3339, new_id, normalize_tags, now_ms, rfc3339_to_ms};

/// 图片与文章条目写入的 schema 版本；保持 1，旧版本仍能读取这些条目。
pub(crate) const ITEM_SCHEMA_VERSION: u32 = 1;
/// 视频剪藏条目写入的 schema 版本；旧图库的历史视频条目也是 2，字段全部可选、可直接读取。
pub(crate) const VIDEO_ITEM_SCHEMA_VERSION: u32 = 2;
/// 当前能读取的最高 schema 版本。
pub(crate) const MAX_ITEM_SCHEMA_VERSION: u32 = VIDEO_ITEM_SCHEMA_VERSION;
pub(crate) const LIBRARY_SCHEMA_VERSION: u32 = 1;

/// `item.json` 的序列化形态；`added_at` / `deleted_at` 用 RFC3339。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ItemJson {
    #[serde(default = "default_schema")]
    pub schema_version: u32,
    pub id: ItemId,
    pub title: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub folders: Vec<FolderId>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default, with = "kind_serde")]
    pub kind: ItemKind,
    #[serde(default, with = "status_serde")]
    pub status: ItemStatus,
    pub added_at: String,
    pub original_filename: String,
    pub ext: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    #[serde(default)]
    pub palette: Vec<String>,
    /// 主色元数据算法版本；缺省 0 表示旧算法，后台静默重算后写入当前版本。
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub palette_version: u32,
    #[serde(default)]
    pub source_path: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    /// 仅本机私有打开链接（小红书分享最小参数）；不进入索引、导出、快照与公开列表。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_open_url: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub excerpt: Option<String>,
    #[serde(default)]
    pub reading_min: u32,
    /// 视频条目时长（毫秒）；其它条目为 0。
    #[serde(default)]
    pub duration_ms: u64,
    /// 视频剪藏来源平台（`x` / `weibo` / `xiaohongshu` 等）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// 视频剪藏抓到的媒体直链（下载时优先使用）；秒存后可为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    /// 站点元数据给出的预计文件体积（字节）；下载前的体量提示，拿不到时为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_bytes: Option<u64>,
    /// 视频播放文件相对路径（如 `files/original.mp4`）；下载完成后写入。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_file: Option<String>,
    /// 条目内全部视频；旧条目缺省为空，读取时由 [`effective_videos`] 合成兼容视图。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub videos: Vec<ItemVideo>,
    #[serde(default)]
    pub cover: Option<String>,
    /// 封面是否由首个视频封面派生（重抓时随视频封面一起更新，不当作文章自有配图）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub cover_derived: bool,
    /// 文章内联图片的本地路径与像素尺寸；旧条目没有该字段时按空表读取。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline_images: Vec<ItemInlineImage>,
    /// 正文图片宽度比例（%）；旧条目缺省为空表。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub image_widths: std::collections::BTreeMap<String, u8>,
    /// 站点图标相对路径（如 `files/site-icon.png`）；采集失败或旧条目为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_icon: Option<String>,
    /// 作者头像相对路径（如 `files/avatar.png`）；采集失败或旧条目为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_avatar: Option<String>,
    /// 派生显示图相对路径（如 `files/render.png`）；SVG/TIFF/BMP/ICO 入库时生成。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<String>,
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub read_progress: f32,
    #[serde(default)]
    pub highlights: Vec<Highlight>,
    /// 图片上的自由标注；旧条目缺省为空表，空表不落盘。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_notes: Vec<ImageNote>,
    /// 视频时间线笔记；旧条目缺省为空表，空表不落盘。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_notes: Vec<VideoNote>,
    #[serde(default)]
    pub failed_images: Vec<String>,
    /// 用户已手动关闭「外链图片未本地化」提示。
    #[serde(default)]
    pub failed_images_dismissed: bool,
    #[serde(default)]
    pub deleted_at: Option<String>,
    /// 最近一次用户可见写入的 RFC3339 UTC 时间；旧条目缺省，由写入口补写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// 单条修订号：每次用户可见写入 +1，缺省 0。
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub rev: u64,
    /// 来源页面提取的拍摄参数（Unsplash 等图片站）；原图无 EXIF 时的兜底。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exif: Option<ItemExif>,
    /// 与本地 Quiet 文档的关联与同步指针；未关联时缺省，旧条目直接兼容。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_doc: Option<QuietDocJson>,
    /// 图库素材星级：0 未评分、1..=5 对应一至五星；未评分不落盘，旧条目缺省为 0。
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub rating: u8,
    /// 图库图片的正文配图出处（一图可多出处）；空表不落盘，旧条目缺省为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<crate::api::ItemSourceRef>,
    /// 可选网页剪藏模板（购物 / 选型 / 表格）；旧条目缺省，缺省即普通正文阅读。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<ClipTemplate>,
    /// AI 对话结构化归档；普通条目缺省。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<crate::chat::ChatArchive>,
    /// 是否为实况照片（静态主图 + 伴生短视频同一素材）；旧条目缺省为 false。
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_live_photo: bool,
    /// 伴生视频相对条目目录的路径（如 `files/live.mov`）；非实况或缺失时为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_photo_video: Option<String>,
    /// 读取时保留下来的未知字段：写回 `item.json` 时原样保留，避免新版本字段丢失。
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// `item.json` 里的 Quiet 关联；字段与 `api::QuietDoc` 一一对应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct QuietDocJson {
    pub library: String,
    #[serde(default)]
    pub library_path: String,
    pub path: String,
    #[serde(default)]
    pub last_rev: String,
    #[serde(default)]
    pub last_synced_at: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub synced_note_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<crate::api::QuietPendingComment>,
    /// Quiet 侧待应用的新版本 rev；旧条目缺省为空。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pending_remote_rev: String,
    /// 已推送批注的 Quiet 线程映射；旧条目缺省为空。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub comment_ids: std::collections::BTreeMap<String, crate::api::QuietCommentSync>,
    /// 明确不推送的历史批注高亮 ID；旧条目缺省为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_note_ids: Vec<String>,
}

impl QuietDocJson {
    pub(crate) fn to_api(&self) -> crate::api::QuietDoc {
        crate::api::QuietDoc {
            library: self.library.clone(),
            library_path: self.library_path.clone(),
            path: self.path.clone(),
            last_rev: self.last_rev.clone(),
            last_synced_at: self.last_synced_at,
            synced_note_ids: self.synced_note_ids.clone(),
            pending: self.pending.clone(),
            pending_remote_rev: self.pending_remote_rev.clone(),
            comment_ids: self.comment_ids.clone(),
            excluded_note_ids: self.excluded_note_ids.clone(),
        }
    }

    pub(crate) fn from_api(doc: &crate::api::QuietDoc) -> Self {
        Self {
            library: doc.library.clone(),
            library_path: doc.library_path.clone(),
            path: doc.path.clone(),
            last_rev: doc.last_rev.clone(),
            last_synced_at: doc.last_synced_at,
            synced_note_ids: doc.synced_note_ids.clone(),
            pending: doc.pending.clone(),
            pending_remote_rev: doc.pending_remote_rev.clone(),
            comment_ids: doc.comment_ids.clone(),
            excluded_note_ids: doc.excluded_note_ids.clone(),
        }
    }
}

/// `item.json` 里的内联图片尺寸；字段与 `api::InlineImage` 一一对应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ItemInlineImage {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

impl ItemInlineImage {
    pub(crate) fn to_api(&self) -> InlineImage {
        InlineImage {
            path: self.path.clone(),
            width: self.width,
            height: self.height,
        }
    }
}

/// `item.json` 里的页面拍摄参数；字段与 `api::Exif` 一一对应。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ItemExif {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iso: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal: Option<String>,
}

impl ItemExif {
    /// 全部字段为空时视为没有参数，不落盘。
    pub(crate) fn is_empty(&self) -> bool {
        self.camera.is_none()
            && self.lens.is_none()
            && self.taken_at.is_none()
            && self.iso.is_none()
            && self.aperture.is_none()
            && self.shutter.is_none()
            && self.focal.is_none()
    }

    pub(crate) fn from_api(exif: &crate::api::Exif) -> Self {
        Self {
            camera: exif.camera.clone(),
            lens: exif.lens.clone(),
            taken_at: exif.taken_at.clone(),
            iso: exif.iso,
            aperture: exif.aperture.clone(),
            shutter: exif.shutter.clone(),
            focal: exif.focal.clone(),
        }
    }

    pub(crate) fn to_api(&self) -> crate::api::Exif {
        crate::api::Exif {
            camera: self.camera.clone(),
            lens: self.lens.clone(),
            taken_at: self.taken_at.clone(),
            iso: self.iso,
            aperture: self.aperture.clone(),
            shutter: self.shutter.clone(),
            focal: self.focal.clone(),
        }
    }
}

fn default_schema() -> u32 {
    ITEM_SCHEMA_VERSION
}

/// `kind` 在 JSON 里是小写字符串；缺失或非法值统一读成 `image`。
mod kind_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::api::ItemKind;

    pub fn serialize<S: Serializer>(
        kind: &ItemKind,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(kind.as_json())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<ItemKind, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(ItemKind::from_json(value.as_str()))
    }
}

/// `status` 在 JSON 里是小写字符串；缺失或非法值统一读成 `filed`。
mod status_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::api::ItemStatus;

    pub fn serialize<S: Serializer>(
        status: &ItemStatus,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(status.as_json())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<ItemStatus, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(ItemStatus::from_json(value.as_str()))
    }
}

impl ItemJson {
    /// 转成接口类型；时间字段损坏时归为 `Corrupt`。
    pub(crate) fn to_item(&self) -> Result<Item> {
        let added_at = rfc3339_to_ms(&self.added_at).ok_or_else(|| {
            CoreError::Corrupt(format!("条目 {} 的 added_at 不是 RFC3339", self.id))
        })?;
        let deleted_at = match self.deleted_at.as_deref() {
            Some(value) => Some(rfc3339_to_ms(value).ok_or_else(|| {
                CoreError::Corrupt(format!("条目 {} 的 deleted_at 不是 RFC3339", self.id))
            })?),
            None => None,
        };
        Ok(Item {
            id: self.id.clone(),
            title: self.title.clone(),
            note: self.note.clone(),
            tags: normalize_tags(&self.tags),
            folders: dedupe(self.folders.clone()),
            favorite: self.favorite,
            kind: self.kind,
            status: self.status,
            added_at,
            original_filename: self.original_filename.clone(),
            ext: self.ext.to_lowercase(),
            bytes: self.bytes,
            width: self.width,
            height: self.height,
            sha256: self.sha256.to_lowercase(),
            palette: self.palette.clone(),
            source_path: self.source_path.clone(),
            source_url: self.source_url.clone(),
            source_open_url: self.source_open_url.clone(),
            author: self.author.clone(),
            published_at: self.published_at.clone(),
            excerpt: self.excerpt.clone(),
            reading_min: self.reading_min,
            duration_ms: self.duration_ms,
            expected_bytes: self.expected_bytes,
            platform: self.platform.clone(),
            video_file: self.video_file.clone(),
            videos: self.videos.clone(),
            cover: self.cover.clone(),
            inline_images: self.inline_images.iter().map(ItemInlineImage::to_api).collect(),
            image_widths: self
                .image_widths
                .iter()
                .filter_map(|(dest, pct)| {
                    let pct = crate::config::typography::clamp_image_width_pct_u8(*pct);
                    (pct < crate::config::typography::IMAGE_WIDTH_PCT_MAX).then(|| (dest.clone(), pct))
                })
                .collect(),
            site_icon: self.site_icon.clone(),
            author_avatar: self.author_avatar.clone(),
            render: self.render.clone(),
            read: self.read,
            read_progress: self.read_progress.clamp(0.0, 1.0),
            highlights: self.highlights.clone(),
            // 真相源历史数据原样返回：读取路径绝不截断、改写或丢弃超限记录。
            image_notes: self.image_notes.clone(),
            video_notes: self.video_notes.clone(),
            failed_images: self.failed_images.clone(),
            failed_images_dismissed: self.failed_images_dismissed,
            deleted_at,
            quiet_doc: self.quiet_doc.as_ref().map(QuietDocJson::to_api),
            rating: self.rating.min(5),
            sources: self.sources.clone(),
            template: self.template.clone(),
            chat: self.chat.clone(),
            is_live_photo: self.is_live_photo,
            live_photo_video: self.live_photo_video.clone(),
        })
    }

    /// 用于全文索引的文本：标题、备注、标签、原文件名、来源链接、摘要、作者、划词高亮与批注。
    pub(crate) fn search_text(&self) -> String {
        let mut parts = vec![self.title.to_lowercase(), self.note.to_lowercase()];
        parts.extend(self.tags.iter().map(|tag| tag.to_lowercase()));
        parts.push(self.original_filename.to_lowercase());
        if let Some(url) = &self.source_url {
            parts.push(url.to_lowercase());
        }
        if let Some(author) = &self.author {
            parts.push(author.to_lowercase());
        }
        if let Some(excerpt) = &self.excerpt {
            parts.push(excerpt.to_lowercase());
        }
        for hl in &self.highlights {
            if !hl.quote.trim().is_empty() {
                parts.push(hl.quote.to_lowercase());
            }
            if !hl.note.trim().is_empty() {
                parts.push(hl.note.to_lowercase());
            }
        }
        for note in &self.image_notes {
            if !note.text.trim().is_empty() {
                parts.push(note.text.trim().to_lowercase());
            }
        }
        for note in &self.video_notes {
            if !note.text.trim().is_empty() {
                parts.push(note.text.trim().to_lowercase());
            }
        }
        parts.join(" ")
    }
}

fn dedupe(mut values: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    values.retain(|value| seen.insert(value.clone()));
    values
}

/// 统一视频视图（磁盘真源版）：`videos` 优先；旧单槽条目自动合成 `v0`。
///
/// `video_json_present` 表示条目目录里是否存在历史 `video.json`（旧带视频文章的判据）。
pub(crate) fn effective_videos(item: &ItemJson, video_json_present: bool) -> Vec<ItemVideo> {
    if !item.videos.is_empty() {
        return item.videos.clone();
    }
    if item.kind != ItemKind::Video
        && item.platform.is_none()
        && item.video_file.is_none()
        && !video_json_present
    {
        return Vec::new();
    }
    // 旧无 videos[] 单槽视频以条目级 item.sha256 / item.bytes 作为内容身份。
    let (legacy_sha, legacy_bytes) = if item.kind == ItemKind::Video {
        let sha = item.sha256.trim();
        (
            (!sha.is_empty()).then(|| sha.to_string()),
            (item.bytes > 0).then_some(item.bytes),
        )
    } else {
        (None, None)
    };
    vec![ItemVideo {
        id: "v0".to_string(),
        source_key: None,
        page_url: item.source_url.clone().unwrap_or_default(),
        media_url: item.media_url.clone(),
        platform: item.platform.clone().unwrap_or_default(),
        poster: item.cover.clone(),
        file: item.video_file.clone(),
        duration_ms: item.duration_ms,
        width: item.width,
        height: item.height,
        bytes: item.bytes,
        content_sha256: legacy_sha,
        content_bytes: legacy_bytes,
        expected_bytes: item.expected_bytes,
        is_gif: false,
    }]
}

/// 判断 `item_dir` 是否为带封面的文章条目（与 `Fullfold::card_cover` 的判定一致）；
/// `item.json` 缺失或损坏时返回 `None`，供缩略图路径索引校验不误伤普通图卡。
pub fn item_dir_is_article_cover(item_dir: &Path) -> Option<bool> {
    let item = read_item_json(item_dir).ok()?;
    Some(item.kind == ItemKind::Article && item.cover.is_some())
}

/// 从磁盘读取并解析 `item.json`（同时返回公开字段隔离原因，供阅读器/导出提示）。
pub(crate) fn read_item_json_with_audit(
    item_dir: &Path,
) -> Result<(ItemJson, Option<crate::article::QuarantineReason>)> {
    let path = item_dir.join("item.json");
    let bytes = fs::read(&path)?;
    let item: ItemJson = serde_json::from_slice(&bytes)
        .map_err(|e| CoreError::Corrupt(format!("{} 解析失败：{e}", path.display())))?;
    if item.schema_version > MAX_ITEM_SCHEMA_VERSION {
        return Err(CoreError::Unsupported(format!(
            "{} 的 schema_version={} 高于当前支持的 {}",
            path.display(),
            item.schema_version,
            MAX_ITEM_SCHEMA_VERSION
        )));
    }
    // 公开读/索引/API 统一走内存隔离投影；旧 item.json 本地字节不写回，私有
    // source_open_url 仅保留本机最小打开链接。
    let mut item = item;
    let reason = scrub_public_item_fields_audited(&mut item);
    Ok((item, reason))
}

/// 从磁盘读取并解析 `item.json`，返回公开投影后的内存副本。
pub(crate) fn read_item_json(item_dir: &Path) -> Result<ItemJson> {
    read_item_json_with_audit(item_dir).map(|(item, _)| item)
}

/// 只审计某条目 `item.json` 的公开字段是否需要隔离（不修改原文件）。
pub(crate) fn item_json_public_quarantine(item_dir: &Path) -> Option<crate::article::QuarantineReason> {
    let Some((_item, reason)) = read_item_json_with_audit(item_dir).ok() else {
        return None;
    };
    reason
}

/// 查找高于当前支持版本的 `item.json`（与 `index::scan` 同一扫描口径）。
///
/// 只有扫描已经遇到失败条目时才调用；旧版应用遇到未来版本条目必须优雅报错拒开，
/// 不能静默跳过并把图库伪装成空的，更不得改写磁盘真相源。
pub(crate) fn future_item_schema(root: &Path) -> Option<String> {
    fn check(dir: &Path) -> Option<String> {
        let path = dir.join("item.json");
        let bytes = fs::read(&path).ok()?;
        let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let version = value.get("schema_version")?.as_u64()?;
        (version > u64::from(MAX_ITEM_SCHEMA_VERSION)).then(|| {
            format!(
                "{} 的 schema_version={} 高于当前支持的 {}",
                path.display(),
                version,
                MAX_ITEM_SCHEMA_VERSION
            )
        })
    }

    for entry in WalkDir::new(root)
        .max_depth(4)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name();
            name != ".fullfold" && name != ".tuxia"
        })
        .filter_map(std::result::Result::ok)
    {
        if entry.file_type().is_dir()
            && entry.file_name().to_string_lossy().starts_with("cap_")
            && let Some(detail) = check(entry.path())
        {
            return Some(detail);
        }
    }
    if let Ok(entries) = fs::read_dir(crate::meta_dir(root).join("trash")) {
        for entry in entries.flatten() {
            if entry.path().is_dir()
                && let Some(detail) = check(&entry.path())
            {
                return Some(detail);
            }
        }
    }
    None
}

/// 统一 touch 入口：用户可见写入或批量导入落盘前更新 `updated_at` 并递增 `rev`。
///
/// 所有经由 [`write_item_json`] 的持久化都会自动走这里，调用方无需重复维护；
/// 需要在不写盘的情况下预计算修订号时也可显式调用。
pub(crate) fn touch_item_json(item: &mut ItemJson, at_ms: i64) {
    item.updated_at = Some(ms_to_rfc3339(at_ms));
    item.rev = item.rev.saturating_add(1);
}

/// 递归投影 JSON 值中的全部公开字符串；返回首个隔离原因。
fn scrub_public_json_strings(
    value: &mut serde_json::Value,
) -> Option<crate::article::QuarantineReason> {
    fn walk(
        value: &mut serde_json::Value,
        reason: &mut Option<crate::article::QuarantineReason>,
    ) {
        match value {
            serde_json::Value::String(text) => {
                match crate::article::project_public_text(text) {
                    crate::article::PublicText::Safe(cleaned) => *text = cleaned,
                    crate::article::PublicText::Quarantined(found) => {
                        reason.get_or_insert(found);
                        text.clear();
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk(item, reason);
                }
            }
            serde_json::Value::Object(map) => {
                for item in map.values_mut() {
                    walk(item, reason);
                }
            }
            _ => {}
        }
    }
    let mut reason = None;
    walk(value, &mut reason);
    reason
}

/// 原地投影 `ItemJson` 的全部公开字段（含嵌套 chat/highlights/notes/videos/extra），
/// 唯一例外是本机私有 `source_open_url`（保留最小化后的打开链接）；返回隔离原因。
pub(crate) fn scrub_public_item_fields_audited(
    item: &mut ItemJson,
) -> Option<crate::article::QuarantineReason> {
    let private = item.source_open_url.clone();
    let mut reason = None;
    if let Ok(mut value) = serde_json::to_value(&*item) {
        reason = scrub_public_json_strings(&mut value);
        if let Ok(mut cleaned) = serde_json::from_value::<ItemJson>(value) {
            cleaned.source_open_url = private;
            *item = cleaned;
        }
    }
    reason
}

/// 原地清洗 `ItemJson` 的全部公开字段；隔离字段清空（绝不保留原文）。
pub(crate) fn scrub_public_item_fields(item: &mut ItemJson) {
    let _ = scrub_public_item_fields_audited(item);
}

/// 统一公开投影：导出的 `item.json` 与 `manifest.json` 必须从同一份脱敏副本派生。
/// 清空私有 `source_open_url` 并递归清洗/隔离全部公开字符串；不修改库内原记录。
pub(crate) fn public_item_projection(item: &ItemJson) -> ItemJson {
    let mut projected = item.clone();
    projected.source_open_url = None;
    if let Ok(mut value) = serde_json::to_value(&projected) {
        let _ = scrub_public_json_strings(&mut value);
        if let Ok(cleaned) = serde_json::from_value::<ItemJson>(value) {
            return cleaned;
        }
    }
    projected
}

/// 原子写 `item.json`；写盘前统一清洗公开字段（保留私有 `source_open_url`）并自动 touch。
pub(crate) fn write_item_json(item_dir: &Path, item: &ItemJson) -> Result<()> {
    let mut touched = item.clone();
    scrub_public_item_fields(&mut touched);
    touch_item_json(&mut touched, now_ms());
    atomic_write_json(&item_dir.join("item.json"), &touched)
}

/// `library.json`；文件夹树与各空间手动创建的标签也放这里，删掉索引仍能恢复。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LibraryJson {
    #[serde(default = "default_library_schema")]
    pub schema_version: u32,
    #[serde(default)]
    pub revision: u64,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub folders: Vec<FolderRecord>,
    #[serde(default)]
    pub clip_tags: Vec<String>,
    #[serde(default)]
    pub gallery_tags: Vec<String>,
    /// 标签自定义图标与颜色（键为归一化标签名）。旧库缺省为空表；
    /// 每项带 `updated_at` / 可选 `id`（`tag_<ULID>`）与 `deleted_at` 墓碑。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tag_styles: std::collections::BTreeMap<String, TagStyleRecord>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pending_folder_cleanup: std::collections::BTreeMap<FolderId, PendingFolderCleanup>,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PendingFolderCleanup {
    pub folders: Vec<FolderId>,
    pub items: Vec<(ItemId, i64)>,
}

fn default_library_schema() -> u32 {
    LIBRARY_SCHEMA_VERSION
}

/// 文件夹元数据；`parent` 为空表示根级；`scope` 隔离剪藏与图库文件夹。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct FolderRecord {
    pub id: FolderId,
    pub name: String,
    #[serde(default)]
    pub parent: Option<FolderId>,
    #[serde(default)]
    pub scope: ScopeFilter,
    /// 自定义图标颜色 `#RRGGBB`；`None` 表示默认石板灰。
    #[serde(default)]
    pub color: Option<String>,
    /// 自定义线性图标或 Emoji；`None` 表示默认文件夹图标。
    #[serde(
        default,
        deserialize_with = "deserialize_icon_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<IconSpec>,
    /// 最近修改时间（unix 毫秒）；旧库缺省为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
    /// 删除墓碑时间（unix 毫秒）；非空记录在读取时视为已删除。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl LibraryJson {
    pub(crate) fn new(root: &Path, name: Option<String>) -> Self {
        let fallback = root
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Fullfold")
            .to_string();
        Self {
            schema_version: LIBRARY_SCHEMA_VERSION,
            revision: 0,
            id: new_id("lib"),
            name: name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(fallback),
            folders: Vec::new(),
            clip_tags: Vec::new(),
            gallery_tags: Vec::new(),
            tag_styles: Default::default(),
            pending_folder_cleanup: Default::default(),
            extra: Default::default(),
        }
    }

    pub(crate) fn tags_for_scope(&self, scope: Option<ScopeFilter>) -> Vec<String> {
        match scope {
            Some(ScopeFilter::Clips) => self.clip_tags.clone(),
            Some(ScopeFilter::Gallery) => self.gallery_tags.clone(),
            None => {
                let mut merged = self.clip_tags.clone();
                for t in &self.gallery_tags {
                    if !merged.contains(t) {
                        merged.push(t.clone());
                    }
                }
                merged
            }
        }
    }

    pub(crate) fn tags_mut_for_scope(&mut self, scope: ScopeFilter) -> &mut Vec<String> {
        match scope {
            ScopeFilter::Clips => &mut self.clip_tags,
            ScopeFilter::Gallery => &mut self.gallery_tags,
        }
    }

    /// 某标签的有效样式 `(icon, color)`；墓碑或缺失返回 `(None, None)`。
    pub(crate) fn effective_tag_style(&self, name: &str) -> (Option<IconSpec>, Option<String>) {
        let key = crate::api::normalize_tag_name(name).unwrap_or_else(|| name.to_string());
        let Some(record) = self.tag_styles.get(&key) else {
            return (None, None);
        };
        (record.effective_icon(), record.effective_color())
    }

    pub(crate) fn folder(&self, id: &str) -> Option<&FolderRecord> {
        self.folders
            .iter()
            .find(|folder| folder.id == id && folder.deleted_at.is_none())
    }

    pub(crate) fn folder_mut(&mut self, id: &str) -> Option<&mut FolderRecord> {
        self.folders
            .iter_mut()
            .find(|folder| folder.id == id && folder.deleted_at.is_none())
    }

    /// 某文件夹及其全部后代 ID。
    pub(crate) fn subtree_ids(&self, id: &str) -> Vec<FolderId> {
        let mut out = vec![id.to_string()];
        let mut cursor = 0;
        while cursor < out.len() {
            let current = out[cursor].clone();
            cursor += 1;
            for folder in &self.folders {
                if folder.deleted_at.is_none()
                    && folder.parent.as_deref() == Some(current.as_str())
                    && !out.contains(&folder.id)
                {
                    out.push(folder.id.clone());
                }
            }
        }
        out
    }

    /// 某文件夹的父链上是否包含 `ancestor`。
    pub(crate) fn is_descendant(&self, id: &str, ancestor: &str) -> bool {
        let mut current = self.folder(id).and_then(|f| f.parent.clone());
        let mut guard = 0;
        while let Some(parent) = current {
            if parent == ancestor {
                return true;
            }
            guard += 1;
            if guard > self.folders.len() + 1 {
                break;
            }
            current = self.folder(&parent).and_then(|f| f.parent.clone());
        }
        false
    }

    pub(crate) fn to_folders_for(
        &self,
        counts: &[(FolderId, usize)],
        scope: Option<ScopeFilter>,
    ) -> Vec<Folder> {
        let mut folders: Vec<Folder> = self
            .folders
            .iter()
            .filter(|record| record.deleted_at.is_none())
            .filter(|record| scope.map(|s| record.scope == s).unwrap_or(true))
            .map(|record| Folder {
                id: record.id.clone(),
                name: record.name.clone(),
                parent: record.parent.clone(),
                color: record.color.clone(),
                icon: crate::icon_style::sanitize_icon_spec(record.icon.as_ref()),
                item_count: counts
                    .iter()
                    .find(|(id, _)| id == &record.id)
                    .map(|(_, count)| *count)
                    .unwrap_or(0),
            })
            .collect();
        folders.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        folders
    }
}

/// 读取 `library.json`。
pub(crate) fn read_library(path: &Path) -> Result<LibraryJson> {
    let bytes = fs::read(path)?;
    let mut library: LibraryJson = serde_json::from_slice(&bytes)
        .map_err(|e| CoreError::Corrupt(format!("{} 解析失败：{e}", path.display())))?;
    if library.schema_version > LIBRARY_SCHEMA_VERSION {
        return Err(CoreError::Unsupported(format!(
            "{} 的 schema_version={} 高于当前支持的 {}",
            path.display(),
            library.schema_version,
            LIBRARY_SCHEMA_VERSION
        )));
    }
    // 修复父链缺失/自指的脏数据，避免文件夹树死循环；墓碑文件夹不参与父链。
    let ids: std::collections::BTreeSet<FolderId> = library
        .folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .map(|f| f.id.clone())
        .collect();
    for folder in &mut library.folders {
        if folder.deleted_at.is_some() {
            continue;
        }
        if let Some(parent) = &folder.parent {
            if parent == &folder.id || !ids.contains(parent) {
                folder.parent = None;
            }
        }
    }
    // 归一化并迁移标签样式（旧库缺省为空表；坏值降级，墓碑保留）。
    library.tag_styles = migrate_tag_styles(&library.tag_styles);
    Ok(library)
}

/// 删除条目时更新 `deleted_at` 的辅助函数。
pub(crate) fn set_deleted_at(item: &mut ItemJson, deleted_at: Option<i64>) {
    item.deleted_at = deleted_at.map(ms_to_rfc3339);
}

/// 把条目目录放到规范位置所需的路径。
pub(crate) fn canonical_dir(root: &Path, item: &ItemJson) -> Result<PathBuf> {
    let added = rfc3339_to_ms(&item.added_at)
        .ok_or_else(|| CoreError::Corrupt(format!("条目 {} 的 added_at 无效", item.id)))?;
    Ok(crate::util::item_dir(root, added, &item.id))
}

/// 模型字段归属：每个 `item.json` / `videos[]` 字段必须显式归入四类之一。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum FieldOwnership {
    /// 内容事实：标题、正文、原件摘要、标注等跨设备一致的内容本身。
    ContentFact,
    /// 共享元数据：组织、状态、同步时间戳与修订号等随库同步的元信息。
    SharedMetadata,
    /// 设备本地状态：本机绝对来源路径、Quiet 本地指针与本地文件槽位。
    DeviceLocal,
    /// 派生缓存：可由原件重算的派生数据（如主色板及其算法版本）。
    DerivedCache,
}

impl FieldOwnership {
    /// 四类归属全集（测试用于确认每类都有字段覆盖）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const ALL: [Self; 4] = [
        Self::ContentFact,
        Self::SharedMetadata,
        Self::DeviceLocal,
        Self::DerivedCache,
    ];
}

/// `ItemJson` 顶层字段归属表（新增字段必须同时更新该表与 `item_model_fields_are_explicitly_classified` 测试）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const ITEM_FIELD_OWNERSHIP: &[(&str, FieldOwnership)] = &[
    ("schema_version", FieldOwnership::ContentFact),
    ("id", FieldOwnership::ContentFact),
    ("title", FieldOwnership::ContentFact),
    ("note", FieldOwnership::ContentFact),
    ("tags", FieldOwnership::SharedMetadata),
    ("folders", FieldOwnership::SharedMetadata),
    ("favorite", FieldOwnership::SharedMetadata),
    ("kind", FieldOwnership::ContentFact),
    ("status", FieldOwnership::SharedMetadata),
    ("added_at", FieldOwnership::ContentFact),
    ("original_filename", FieldOwnership::ContentFact),
    ("ext", FieldOwnership::ContentFact),
    ("bytes", FieldOwnership::ContentFact),
    ("width", FieldOwnership::ContentFact),
    ("height", FieldOwnership::ContentFact),
    ("sha256", FieldOwnership::ContentFact),
    ("palette", FieldOwnership::DerivedCache),
    ("palette_version", FieldOwnership::DerivedCache),
    ("source_path", FieldOwnership::DeviceLocal),
    ("source_url", FieldOwnership::ContentFact),
    ("source_open_url", FieldOwnership::DeviceLocal),
    ("author", FieldOwnership::ContentFact),
    ("published_at", FieldOwnership::ContentFact),
    ("excerpt", FieldOwnership::ContentFact),
    ("reading_min", FieldOwnership::ContentFact),
    ("duration_ms", FieldOwnership::ContentFact),
    ("platform", FieldOwnership::ContentFact),
    ("media_url", FieldOwnership::ContentFact),
    ("expected_bytes", FieldOwnership::ContentFact),
    ("video_file", FieldOwnership::DeviceLocal),
    ("videos", FieldOwnership::ContentFact),
    ("cover", FieldOwnership::ContentFact),
    ("cover_derived", FieldOwnership::ContentFact),
    ("inline_images", FieldOwnership::ContentFact),
    ("image_widths", FieldOwnership::ContentFact),
    ("site_icon", FieldOwnership::ContentFact),
    ("author_avatar", FieldOwnership::ContentFact),
    ("render", FieldOwnership::ContentFact),
    ("read", FieldOwnership::SharedMetadata),
    ("read_progress", FieldOwnership::SharedMetadata),
    ("highlights", FieldOwnership::ContentFact),
    ("image_notes", FieldOwnership::ContentFact),
    ("video_notes", FieldOwnership::ContentFact),
    ("failed_images", FieldOwnership::ContentFact),
    ("failed_images_dismissed", FieldOwnership::ContentFact),
    ("deleted_at", FieldOwnership::ContentFact),
    ("updated_at", FieldOwnership::SharedMetadata),
    ("rev", FieldOwnership::SharedMetadata),
    ("exif", FieldOwnership::ContentFact),
    ("quiet_doc", FieldOwnership::DeviceLocal),
    ("rating", FieldOwnership::SharedMetadata),
    ("sources", FieldOwnership::ContentFact),
    ("template", FieldOwnership::ContentFact),
    ("chat", FieldOwnership::ContentFact),
    ("is_live_photo", FieldOwnership::ContentFact),
    ("live_photo_video", FieldOwnership::ContentFact),
    ("extra", FieldOwnership::SharedMetadata),
];

/// `ItemVideo` 字段归属表：`file` 指向本机已下载文件，其余为跨设备共享的媒体元数据。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const ITEM_VIDEO_FIELD_OWNERSHIP: &[(&str, FieldOwnership)] = &[
    ("id", FieldOwnership::ContentFact),
    ("source_key", FieldOwnership::ContentFact),
    ("page_url", FieldOwnership::ContentFact),
    ("media_url", FieldOwnership::ContentFact),
    ("platform", FieldOwnership::ContentFact),
    ("poster", FieldOwnership::ContentFact),
    ("file", FieldOwnership::DeviceLocal),
    ("duration_ms", FieldOwnership::ContentFact),
    ("width", FieldOwnership::ContentFact),
    ("height", FieldOwnership::ContentFact),
    ("bytes", FieldOwnership::ContentFact),
    ("content_sha256", FieldOwnership::ContentFact),
    ("content_bytes", FieldOwnership::ContentFact),
    ("expected_bytes", FieldOwnership::ContentFact),
    ("is_gif", FieldOwnership::ContentFact),
];

#[cfg(test)]
mod ownership_tests {
    use super::{ITEM_FIELD_OWNERSHIP, ITEM_VIDEO_FIELD_OWNERSHIP, FieldOwnership, ItemJson, touch_item_json};
    use crate::api::ItemVideo;
    use crate::util::rfc3339_to_ms;

    fn minimal_item_json() -> serde_json::Value {
        serde_json::json!({
            "id": "cap_0123456789abcdefghjkmnpqr",
            "title": "旧库条目",
            "added_at": "2026-01-02T03:04:05.000Z",
            "original_filename": "a.png",
            "ext": "png",
            "bytes": 12,
            "width": 1,
            "height": 1,
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
        })
    }

    #[test]
    fn old_item_json_without_sync_fields_reads_with_zero_rev() {
        let item: ItemJson = serde_json::from_value(minimal_item_json()).unwrap();
        assert_eq!(item.rev, 0);
        assert_eq!(item.updated_at, None);
        // 写回时缺省值不落盘，旧库保持干净。
        let value = serde_json::to_value(&item).unwrap();
        assert!(value.get("rev").is_none());
        assert!(value.get("updated_at").is_none());
    }

    #[test]
    fn touch_item_json_bumps_rev_and_writes_utc_rfc3339() {
        let mut item: ItemJson = serde_json::from_value(minimal_item_json()).unwrap();
        touch_item_json(&mut item, 1_767_225_600_123);
        assert_eq!(item.rev, 1);
        let stamp = item.updated_at.clone().unwrap();
        assert!(stamp.ends_with('Z'), "updated_at 必须是 UTC RFC3339：{stamp}");
        assert_eq!(rfc3339_to_ms(&stamp), Some(1_767_225_600_123));
        touch_item_json(&mut item, 1_767_225_601_000);
        assert_eq!(item.rev, 2);
    }

    #[test]
    fn item_model_fields_are_explicitly_classified() {
        let item: ItemJson = serde_json::from_value(minimal_item_json()).unwrap();
        // 穷举解构：新增任何 ItemJson 字段都会让这里编译失败，迫使同步更新归属表与 FORMAT.md。
        let ItemJson {
            schema_version: _, id: _, title: _, note: _, tags: _, folders: _, favorite: _, kind: _,
            status: _, added_at: _, original_filename: _, ext: _, bytes: _, width: _, height: _,
            sha256: _, palette: _, palette_version: _, source_path: _, source_url: _, author: _,
            source_open_url: _,
            published_at: _, excerpt: _, reading_min: _, duration_ms: _, platform: _, media_url: _,
            expected_bytes: _, video_file: _, videos: _, cover: _, cover_derived: _, inline_images: _,
            image_widths: _, site_icon: _, author_avatar: _, render: _, read: _, read_progress: _,
            highlights: _, image_notes: _, video_notes: _, failed_images: _, failed_images_dismissed: _,
            deleted_at: _, updated_at: _, rev: _, exif: _, quiet_doc: _, rating: _, sources: _,
            template: _, chat: _, is_live_photo: _, live_photo_video: _, extra: _,
        } = item;
        let fields = [
            "schema_version", "id", "title", "note", "tags", "folders", "favorite", "kind",
            "status", "added_at", "original_filename", "ext", "bytes", "width", "height", "sha256",
            "palette", "palette_version", "source_path", "source_url", "source_open_url", "author", "published_at",
            "excerpt", "reading_min", "duration_ms", "platform", "media_url", "expected_bytes",
            "video_file", "videos", "cover", "cover_derived", "inline_images", "image_widths",
            "site_icon", "author_avatar", "render", "read", "read_progress", "highlights",
            "image_notes", "video_notes", "failed_images", "failed_images_dismissed", "deleted_at",
            "updated_at", "rev", "exif", "quiet_doc", "rating", "sources", "template", "chat",
            "is_live_photo", "live_photo_video", "extra",
        ];
        let mut classified: Vec<&str> = ITEM_FIELD_OWNERSHIP.iter().map(|(name, _)| *name).collect();
        let mut destructured: Vec<&str> = fields.to_vec();
        classified.sort_unstable();
        destructured.sort_unstable();
        assert_eq!(classified, destructured);
        for class in FieldOwnership::ALL {
            assert!(
                ITEM_FIELD_OWNERSHIP.iter().any(|(_, owner)| *owner == class),
                "字段归属分类 {class:?} 必须有字段覆盖"
            );
        }
        let owner = |name: &str| {
            ITEM_FIELD_OWNERSHIP
                .iter()
                .find(|(field, _)| *field == name)
                .map(|(_, owner)| *owner)
                .unwrap()
        };
        assert_eq!(owner("source_path"), FieldOwnership::DeviceLocal);
        assert_eq!(owner("quiet_doc"), FieldOwnership::DeviceLocal);
        assert_eq!(owner("palette"), FieldOwnership::DerivedCache);
        assert_eq!(owner("updated_at"), FieldOwnership::SharedMetadata);
        assert_eq!(owner("rev"), FieldOwnership::SharedMetadata);
    }

    #[test]
    fn item_video_fields_are_explicitly_classified() {
        let video: ItemVideo = serde_json::from_value(serde_json::json!({ "id": "v0", "page_url": "" })).unwrap();
        let ItemVideo {
            id: _, source_key: _, page_url: _, media_url: _, platform: _, poster: _, file: _,
            duration_ms: _, width: _, height: _, bytes: _, content_sha256: _, content_bytes: _,
            expected_bytes: _, is_gif: _,
        } = video;
        let fields = [
            "id", "source_key", "page_url", "media_url", "platform", "poster", "file",
            "duration_ms", "width", "height", "bytes", "content_sha256", "content_bytes",
            "expected_bytes", "is_gif",
        ];
        let mut classified: Vec<&str> =
            ITEM_VIDEO_FIELD_OWNERSHIP.iter().map(|(name, _)| *name).collect();
        let mut destructured: Vec<&str> = fields.to_vec();
        classified.sort_unstable();
        destructured.sort_unstable();
        assert_eq!(classified, destructured);
        let file_owner = ITEM_VIDEO_FIELD_OWNERSHIP
            .iter()
            .find(|(name, _)| *name == "file")
            .map(|(_, owner)| *owner)
            .unwrap();
        assert_eq!(file_owner, FieldOwnership::DeviceLocal);
    }
}
