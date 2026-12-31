//! 视频剪藏：平台识别、秒存入库（封面 + 元数据）与手动下载升级（单条、不追更）。
//!
//! 合规护栏：下载只能由用户手动单条触发；检测到 DRM / 会员内容明确拒绝；
//! 下载失败退避重试；抓到的内容仅限个人归档，不得再分发。

// 网页演示（wasm）只编译契约类型：文件系统 / 进程 / 网络相关的子模块与函数全部
// 按平台门控；界面层引用的类型（`EngineTool` / `StructuredCookie` 等）与
// `detect_platform` 两侧共享，避免界面代码出现平台分支。
#[cfg(not(target_family = "wasm"))]
mod download;
#[cfg(not(target_family = "wasm"))]
mod extras;
#[cfg(not(target_family = "wasm"))]
mod manifest;
#[cfg(not(target_family = "wasm"))]
mod probe;
#[cfg(not(target_family = "wasm"))]
pub mod cookies;

#[cfg(all(debug_assertions, not(target_family = "wasm")))]
pub use download::allow_loopback_media_for_tests;
#[cfg(not(target_family = "wasm"))]
pub use download::{VideoDownloadEvent, VideoPhase};
#[cfg(not(target_family = "wasm"))]
pub use extras::{
    engine_preview, ensure_engine, ensure_engine_with_cancel, install_from_file, installed_engine,
    installed_path, is_installed, EngineInstallEvent, EngineInstallOptions, EnginePreview,
};
#[cfg(not(target_family = "wasm"))]
pub use manifest::EngineArtifact;
#[cfg(not(target_family = "wasm"))]
pub use probe::{probe_url, VideoProbe};

use std::path::PathBuf;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::api::ItemId;
#[cfg(not(target_family = "wasm"))]
use crate::api::ItemVideo;
#[cfg(not(target_family = "wasm"))]
use crate::backend::Fullfold;
#[cfg(not(target_family = "wasm"))]
use crate::model::{ItemJson, effective_videos, read_item_json, write_item_json};
#[cfg(not(target_family = "wasm"))]
use crate::staging::StagedItem;
#[cfg(not(target_family = "wasm"))]
use crate::util::{atomic_write, item_dir, ms_to_rfc3339, new_id, now_ms, rfc3339_to_ms};
#[cfg(not(target_family = "wasm"))]
use crate::{article, capture};

/// 视频剪藏请求：字段与本地桥 `POST /v1/capture/video` 的 JSON 载荷一致。
///
/// 桌面粘贴链接入口在入库前会用元数据探测补全 `title` / `poster` / `duration_ms`，
/// 桥载荷则由扩展直接提供这些字段（扩展拿不到时长时留空）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VideoClippingRequest {
    /// 来源页面 URL。
    pub page_url: String,
    /// 扩展抓到的媒体直链；为空时下载回退到来源页。
    #[serde(default)]
    pub media_url: Option<String>,
    /// 标题；为空时用「未命名视频」。
    #[serde(default)]
    pub title: String,
    /// 封面地址：`http(s)` URL 或 `data:` 内联图片。
    #[serde(default)]
    pub poster: Option<String>,
    /// 来源平台标识：`x` / `weibo` / `xiaohongshu` 等；为空时按 URL 推断。
    #[serde(default)]
    pub platform: Option<String>,
    /// 抓取时间（RFC3339，可空；仅作记录，目录归档时间仍以入库时刻为准）。
    #[serde(default)]
    pub captured_at: Option<String>,
    /// 时长（毫秒），桌面探测入口填入；桥载荷可为空。
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// 站点元数据给出的预计文件体积（字节）；桥载荷与拿不到时为空。
    #[serde(default)]
    pub expected_bytes: Option<u64>,
    /// 剪藏时顺手打上的标签。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 剪藏时顺手归入的文件夹 ID。
    #[serde(default)]
    pub folders: Vec<String>,
    /// 仅本机私有打开链接（小红书分享最小 xsec_token）；不进入公开来源/导出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_url: Option<String>,
}

/// 秒存结果。
#[derive(Debug, Clone)]
pub struct VideoIntakeOutcome {
    /// 条目 ID；重复时返回已有条目的 ID。
    pub id: ItemId,
    /// 是否命中同来源的视频剪藏。
    pub duplicate: bool,
}

/// 视频条目状态（供界面显示「可播放 / 可下载」）。
#[derive(Debug, Clone, Default)]
pub struct VideoState {
    /// 是否已下载可离线播放。
    pub ready: bool,
    /// 播放文件绝对路径（已下载时）。
    pub file: Option<PathBuf>,
    /// 已下载字节数；秒存条目为 0。
    pub bytes: u64,
}

/// yt-dlp 与 ffmpeg 的安装路径。
#[derive(Debug, Clone)]
pub struct VideoToolset {
    /// yt-dlp 可执行文件绝对路径。
    pub yt_dlp: PathBuf,
    /// ffmpeg 可执行文件绝对路径。
    pub ffmpeg: PathBuf,
}

/// 单条手动下载选项。
#[derive(Clone, Default)]
pub struct VideoDownloadOptions {
    /// 一次性 Cookie 请求头（如 `name=value; name2=value2`）。
    /// 旧客户端兼容字段；只在本次进程内使用，绝不落盘。
    pub cookie_header: Option<String>,
    /// 结构化 Cookie（桥侧新会话首选）：按域/路径/HTTPS 精确匹配，逐跳重定向不泄露。
    pub cookies: Vec<StructuredCookie>,
    /// 强制重新下载：已存在播放文件时也重新抓取（「重新下载视频」菜单）。
    pub force: bool,
}

impl std::fmt::Debug for VideoDownloadOptions {
    /// 手写 Debug：cookie_header 与结构化 Cookie 的值一律脱敏，避免日志泄露登录态。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoDownloadOptions")
            .field(
                "cookie_header",
                &self.cookie_header.as_ref().map(|_| "[REDACTED]"),
            )
            .field("cookies", &format!("[{} 条已脱敏]", self.cookies.len()))
            .field("force", &self.force)
            .finish()
    }
}

/// 删除本地视频文件的结果：释放字节数与实际被删的视频槽位（与删除前选择同一份数据）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletedVideoFile {
    /// 实际释放的字节数。
    pub freed_bytes: u64,
    /// 实际被删除的视频槽位 ID（如 `v1`、`v2`；旧单槽兼容 `v0`）。
    pub video_id: String,
    /// 该条目首条视频槽位 ID，供界面清理首条空键别名完成记录。
    pub first_video_id: String,
}

/// 下载完成摘要。
#[derive(Debug, Clone)]
pub struct VideoDownloadSummary {
    /// 本次下载的条目内视频 ID（`v0` 为旧单槽兼容条目）。
    pub video_id: String,
    /// 是否本来就已可播放（未重复下载）。
    pub already_ready: bool,
    /// 文件字节数。
    pub bytes: u64,
    /// 文件 SHA-256（小写十六进制）。
    pub sha256: String,
    /// 时长（毫秒）。
    pub duration_ms: u64,
    /// 宽。
    pub width: u32,
    /// 高。
    pub height: u32,
    /// 播放文件绝对路径。
    pub path: PathBuf,
    /// 下载后生效的视频专属封面相对路径（`files/videos/<vid>.jpg|webp` 等；文件实际存在才有值）。
    pub poster: Option<String>,
    /// 下载后条目列表封面相对路径（实际文件存在；已有文章配图封面保持不变）。
    pub cover: Option<String>,
}

/// 视频业务错误：界面按类型给出不同提示与重试入口。
#[derive(Debug, Clone, thiserror::Error)]
pub enum VideoError {
    /// 引擎尚未安装或不可用。
    #[error("视频引擎未安装：{0}")]
    EngineMissing(String),
    /// 需要登录、会员或授权（VIP / 私有内容）。
    #[error("需要登录或会员：{0}")]
    LoginRequired(String),
    /// 来源返回 404/410：链接可能已失效（提示保持克制，不武断认定过期）。
    #[error("链接可能已失效：{0}")]
    LinkExpired(String),
    /// 内容受 DRM 保护，明确拒绝。
    #[error("受 DRM 保护，已拒绝：{0}")]
    DrmProtected(String),
    /// 地区限制。
    #[error("地区受限：{0}")]
    RegionBlocked(String),
    /// 当前不支持的内容（直播、非视频页等）。
    #[error("不支持：{0}")]
    Unsupported(String),
    /// 网络失败。
    #[error("网络失败：{0}")]
    Network(String),
    /// 用户取消。
    #[error("已取消下载")]
    Cancelled,
    /// 其它失败。
    #[error("{0}")]
    Other(String),
}

impl From<crate::api::CoreError> for VideoError {
    fn from(error: crate::api::CoreError) -> Self {
        match error {
            crate::api::CoreError::Unsupported(detail) => VideoError::Unsupported(detail),
            error => VideoError::Other(error.to_string()),
        }
    }
}

/// 可由首启引导下载的外部引擎。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineTool {
    /// 视频下载器。
    YtDlp,
    /// 合流 / remux 工具。
    Ffmpeg,
}

impl EngineTool {
    /// 安装目录名。
    pub const fn dir_name(self) -> &'static str {
        match self {
            EngineTool::YtDlp => "yt-dlp",
            EngineTool::Ffmpeg => "ffmpeg",
        }
    }

    /// 展示名。
    pub const fn label(self) -> &'static str {
        match self {
            EngineTool::YtDlp => "yt-dlp",
            EngineTool::Ffmpeg => "ffmpeg",
        }
    }

    /// 默认可执行文件名（本地导入在该平台上应使用的名字）。
    pub fn binary_name(self) -> &'static str {
        if cfg!(windows) {
            match self {
                EngineTool::YtDlp => "yt-dlp.exe",
                EngineTool::Ffmpeg => "ffmpeg.exe",
            }
        } else {
            match self {
                EngineTool::YtDlp => "yt-dlp",
                EngineTool::Ffmpeg => "ffmpeg",
            }
        }
    }
}

/// 已安装引擎的来源：应用管理的固定版本，或用户从本地文件导入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledKind {
    /// 应用下载并校验过的固定版本。
    Managed,
    /// 用户从本地文件导入的版本。
    Imported,
}

/// 结构化 Cookie；字段与浏览器 `cookies` API 对齐，只保留下载需要的部分。
///
/// 类型定义放在未按平台门控的模块根部（网页演示只读不下载，但界面共用同一套
/// 下载状态）；Cookie 匹配 / 落盘逻辑仍在 `cookies` 子模块内。
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct StructuredCookie {
    /// Cookie 域（可带前导点表示共享子域）。
    pub domain: String,
    /// 是否仅限该主机（浏览器 `hostOnly`）。
    #[serde(default)]
    pub host_only: bool,
    /// 生效路径。
    #[serde(default = "default_cookie_path")]
    pub path: String,
    /// 是否仅 HTTPS。
    #[serde(default)]
    pub secure: bool,
    /// 过期时间（unix 秒，可带小数）；会话 Cookie 为 `None`。
    #[serde(default)]
    pub expiration_date: Option<f64>,
    /// Cookie 名。
    pub name: String,
    /// Cookie 值；Debug 一律脱敏。
    pub value: String,
}

/// 会话 Cookie 的默认路径。
fn default_cookie_path() -> String {
    "/".to_string()
}

impl std::fmt::Debug for StructuredCookie {
    /// 手写 Debug：值一律脱敏，避免日志 / panic 信息泄露登录态。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StructuredCookie")
            .field("domain", &self.domain)
            .field("host_only", &self.host_only)
            .field("path", &self.path)
            .field("secure", &self.secure)
            .field("expiration_date", &self.expiration_date)
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

/// 按 URL 推断来源平台标识（委托 `crate::sites` 唯一真相源）。
pub fn detect_platform(url: &str) -> Option<String> {
    crate::sites::detect_video_platform(url).map(str::to_string)
}

#[cfg(not(target_family = "wasm"))]
impl Fullfold {
    /// 秒存视频剪藏：只写封面与元数据，不触发视频下载；同来源 URL 不重复入库。
    pub(crate) fn store_video_clipping(
        &self,
        request: &VideoClippingRequest,
    ) -> std::result::Result<VideoIntakeOutcome, VideoError> {
        self.ensure_writable()?;
        let raw_page_url = request.page_url.trim();
        if raw_page_url.is_empty() || url::Url::parse(raw_page_url).is_err() {
            return Err(VideoError::Unsupported("缺少合法的视频链接".to_string()));
        }
        let page_url = {
            let cleaned = article::clean_source_url(raw_page_url);
            if cleaned.is_empty() { raw_page_url.to_string() } else { cleaned }
        };
        let source_url_norm = article::normalize_url(Some(raw_page_url));
        let tags = crate::util::normalize_tags(request.tags.iter().map(String::as_str));
        {
            let _guard = self.write_guard()?;
            if let Some(duplicate) = self.merge_video_duplicate_locked(&source_url_norm, &tags, &request.folders)? {
                return Ok(duplicate);
            }
        }

        let title = {
            let title = request.title.trim();
            if title.is_empty() {
                "未命名视频".to_string()
            } else {
                title.to_string()
            }
        };
        let platform = request
            .platform
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| detect_platform(&page_url));
        let media_url = request
            .media_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);

        // 封面尽力而为：抓不到也照常入库，卡片先显示占位。
        let poster = request
            .poster
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .and_then(|raw| fetch_poster(raw, &page_url).ok());

        let added_at = request
            .captured_at
            .as_deref()
            .and_then(rfc3339_to_ms)
            .unwrap_or_else(now_ms);
        let id = new_id("cap");
        let final_dir = item_dir(self.root(), added_at, &id);
        let (cover, width, height, palette) = match &poster {
            Some(poster) => (
                Some(format!("files/poster.{}", poster.ext)),
                poster.width,
                poster.height,
                poster.palette.clone(),
            ),
            None => (None, 0, 0, Vec::new()),
        };
        // 秒存条目固定是单视频：`v0` 沿用 `files/original.mp4` 兼容槽。
        let videos = vec![ItemVideo {
            id: "v0".to_string(),
            source_key: None,
            page_url: page_url.clone(),
            media_url: media_url.clone(),
            platform: platform.clone().unwrap_or_default(),
            poster: cover.clone(),
            file: None,
            duration_ms: request.duration_ms.unwrap_or(0),
            width,
            height,
            bytes: 0,
            content_sha256: None,
            content_bytes: None,
            expected_bytes: request.expected_bytes,
            is_gif: false,
        }];
        // 联网期间另一实例可能已剪藏同一条目，或者修改了目标文件夹。
        let _guard = self.write_guard()?;
        if let Some(duplicate) = self.merge_video_duplicate_locked(&source_url_norm, &tags, &request.folders)? {
            return Ok(duplicate);
        }
        let folders = self.valid_capture_folders(&request.folders)?;
        let mut item = ItemJson {
            schema_version: crate::model::VIDEO_ITEM_SCHEMA_VERSION,
            id: id.clone(),
            title,
            note: String::new(),
            tags: tags.clone(),
            folders: folders.clone(),
            favorite: false,
            kind: crate::api::ItemKind::Video,
            status: if folders.is_empty() {
                crate::api::ItemStatus::Inbox
            } else {
                crate::api::ItemStatus::Filed
            },
            added_at: ms_to_rfc3339(added_at),
            original_filename: "video.mp4".to_string(),
            ext: "mp4".to_string(),
            bytes: 0,
            width,
            height,
            sha256: String::new(),
            palette,
            palette_version: crate::palette::VERSION,
            source_path: None,
            source_url: Some(page_url.clone()),
            source_open_url: crate::article::resolve_source_open_url(
                request.private_url.as_deref().or(Some(raw_page_url)),
                &page_url,
            ),
            author: None,
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: request.duration_ms.unwrap_or(0),
            platform,
            media_url,
            expected_bytes: request.expected_bytes,
            video_file: None,
            videos,
            cover,
            cover_derived: false,
            inline_images: Vec::new(),
            image_widths: std::collections::BTreeMap::new(),
            site_icon: None,
            author_avatar: None,
            render: None,
            read: false,
            read_progress: 0.0,
            highlights: Vec::new(),
            image_notes: Vec::new(),
            video_notes: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            exif: None,
            quiet_doc: None,
            rating: 0,
            sources: Vec::new(),
            template: None,
            is_live_photo: false,
            live_photo_video: None,
            updated_at: None,
            rev: 0,
            chat: None,
            extra: Default::default(),
        };

        let staged = StagedItem::new(self.meta_path(), &id, "video-capture")?;
        let was_dirty = self.mark_dirty()?;
        let mut moved = false;
        let result = (|| -> crate::api::Result<()> {
            let staging = staged.payload();
            std::fs::create_dir_all(staging.join("files"))?;
            if let Some(poster) = &poster {
                atomic_write(
                    &staging.join("files").join(format!("poster.{}", poster.ext)),
                    &poster.bytes,
                )?;
            }
            crate::model::scrub_public_item_fields(&mut item);
            write_item_json(staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(crate::api::CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            crate::sync::mark_dirty_id(self, &id)?;
            staged.publish(&final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();

        if result.is_err() {
            if moved {
                let _ = std::fs::remove_dir_all(&final_dir);
            }
        }
        let _ = self.finish_mutation(was_dirty);
        result?;
        crate::sync::record_created(self, &final_dir)?;
        Ok(VideoIntakeOutcome {
            id,
            duplicate: false,
        })
    }

    /// 重复秒存时把新标签/文件夹并进已有视频条目（不白存一次剪藏）。
    fn merge_video_duplicate_locked(
        &self,
        source_url_norm: &str,
        tags: &[String],
        folders: &[crate::api::FolderId],
    ) -> crate::api::Result<Option<VideoIntakeOutcome>> {
        let existing = self.db()?.find_video_duplicate(source_url_norm)?;
        let Some(id) = existing else {
            return Ok(None);
        };
        let folders = self.valid_capture_folders(folders)?;
        self.merge_video_meta_locked(&id, tags, &folders)?;
        Ok(Some(VideoIntakeOutcome { id, duplicate: true }))
    }

    fn merge_video_meta_locked(
        &self,
        id: &ItemId,
        tags: &[String],
        folders: &[crate::api::FolderId],
    ) -> crate::api::Result<()> {
        if tags.is_empty() && folders.is_empty() {
            return Ok(());
        }
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        let mut changed = false;
        for tag in tags {
            if !item.tags.iter().any(|existing| existing == tag) {
                item.tags.push(tag.clone());
                changed = true;
            }
        }
        for folder in folders {
            if !item.folders.contains(folder) {
                item.folders.push(folder.clone());
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        if item.status == crate::api::ItemStatus::Inbox && !item.folders.is_empty() {
            item.status = crate::api::ItemStatus::Filed;
        }
        let was_dirty = self.mark_dirty()?;
        crate::sync::mark_dirty_id(self, id)?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        crate::sync::record_updated(self, &located.dir)?;
        Ok(())
    }

    /// 读取视频条目的可播放状态（多视频条目取第一条已下载的文件）。
    pub(crate) fn video_state_of(&self, id: &ItemId) -> crate::api::Result<VideoState> {
        let located = self.locate(id)?;
        let item = read_item_json(&located.dir)?;
        let videos = effective_videos(&item, located.dir.join("video.json").is_file());
        if videos.is_empty() {
            return Err(crate::api::CoreError::Unsupported(format!(
                "条目 {id} 不是视频"
            )));
        }
        let readable_video_file = |path: &std::path::Path| {
            std::fs::metadata(path)
                .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        };
        let file = videos
            .iter()
            .filter_map(|video| video.file.as_deref())
            .map(|relative| located.dir.join(relative))
            .find(|path| readable_video_file(path))
            .or_else(|| {
                // 历史条目可能只有 files/original.mp4 而没有 video_file 指针。
                let legacy = located.dir.join("files").join("original.mp4");
                readable_video_file(&legacy).then_some(legacy)
            });
        let bytes = file.as_ref().and_then(|path| std::fs::metadata(path).ok()).map(|meta| meta.len()).unwrap_or(0);
        Ok(VideoState {
            ready: file.is_some(),
            file,
            bytes,
        })
    }

    /// 手动下载单条视频（兼容入口）：默认处理条目里的第一个视频。
    pub(crate) fn download_video_file(
        &self,
        id: &ItemId,
        tools: &VideoToolset,
        options: &VideoDownloadOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(VideoDownloadEvent),
    ) -> std::result::Result<VideoDownloadSummary, VideoError> {
        self.ensure_writable()?;
        let located = self.locate(id)?;
        let item = read_item_json(&located.dir)?;
        let videos = effective_videos(&item, located.dir.join("video.json").is_file());
        let video_id = videos
            .first()
            .map(|video| video.id.clone())
            .unwrap_or_else(|| "v0".to_string());
        self.download_item_video(id, &video_id, tools, options, cancel, progress)
    }

    /// 按 `video_id` 下载条目内的一条视频：直链优先（无后缀也认），失败回退原页解析。
    ///
    /// 新条目落 `files/videos/<vid>.mp4`；旧单槽条目（`v0` / 无 `videos` 数组）沿用
    /// `files/original.mp4`。完成后原子更新 `item.json` 中对应 `ItemVideo`。
    pub(crate) fn download_item_video(
        &self,
        id: &str,
        video_id: &str,
        tools: &VideoToolset,
        options: &VideoDownloadOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(VideoDownloadEvent),
    ) -> std::result::Result<VideoDownloadSummary, VideoError> {
        self.ensure_writable()?;
        progress(VideoDownloadEvent::Phase(VideoPhase::Resolving));
        let prepare = self.write_guard()?;
        let located = self.locate(id)?;
        if located.trashed {
            return Err(VideoError::Other("条目在回收站，先恢复再下载".to_string()));
        }
        let mut item = read_item_json(&located.dir)?;
        let videos = effective_videos(&item, located.dir.join("video.json").is_file());
        if videos.is_empty() {
            return Err(VideoError::Unsupported(format!("条目 {id} 不是视频")));
        }
        let target = videos
            .iter()
            .find(|video| video.id == video_id)
            .cloned()
            .ok_or_else(|| VideoError::Unsupported(format!("条目 {id} 没有视频 {video_id}")))?;
        if target.id != "v0" && !crate::api::valid_video_id(&target.id) {
            return Err(VideoError::Unsupported(format!("视频 ID 非法：{}", target.id)));
        }
        let legacy_slot = target.id == "v0";
        let target_rel = if legacy_slot {
            "files/original.mp4".to_string()
        } else {
            format!("files/videos/{}.mp4", target.id)
        };
        let target_path = located.dir.join(&target_rel);
        // 空文件/0 字节不是已下载视频：继续走下载覆盖，不能当作可播放或已保存。
        if !options.force
            && target_path.is_file()
            && std::fs::metadata(&target_path).is_ok_and(|meta| meta.len() > 0)
        {
            let bytes = std::fs::metadata(&target_path)
                .map(|meta| meta.len())
                .unwrap_or(target.bytes);
            // 内容身份（完整 SHA-256 与字节数）：已有可信值直接复用，否则流式计算。
            let content_sha256 = if target
                .content_sha256
                .as_deref()
                .is_some_and(|sha| !sha.is_empty())
                && target.content_bytes == Some(bytes)
            {
                target.content_sha256.clone().unwrap_or_default()
            } else if item.kind == crate::api::ItemKind::Video
                && !item.sha256.is_empty()
                && bytes == item.bytes
            {
                item.sha256.clone()
            } else {
                sha256_file(&target_path)?.1
            };
            // 旧版本已下载但尚未记录内容身份的条目：顺手补齐写回，不触发重新下载。
            let mut identity_backfilled = false;
            if !item.videos.is_empty()
                && let Some(slot) = item.videos.iter_mut().find(|video| video.id == target.id)
                && (slot.content_sha256.as_deref() != Some(content_sha256.as_str())
                    || slot.content_bytes != Some(bytes))
            {
                slot.content_sha256 = Some(content_sha256.clone());
                slot.content_bytes = Some(bytes);
                identity_backfilled = true;
            }
            if identity_backfilled {
                let was_dirty = self.mark_dirty()?;
                crate::sync::mark_dirty_id(self, id)?;
                write_item_json(&located.dir, &item)?;
                self.db()?.update_fields(&item, false)?;
                self.finish_mutation(was_dirty)?;
                crate::sync::record_updated(self, &located.dir)?;
            }
            let sha256 = content_sha256;
            let (poster_rel, cover_rel) = download_poster_metadata(&located.dir, &item, &target.id);
            return Ok(VideoDownloadSummary {
                video_id: target.id.clone(),
                already_ready: true,
                bytes,
                sha256,
                duration_ms: if target.duration_ms > 0 {
                    target.duration_ms
                } else {
                    item.duration_ms
                },
                width: target.width,
                height: target.height,
                path: target_path,
                poster: poster_rel,
                cover: cover_rel,
            });
        }
        let page_url = target.page_url.trim().to_string();
        let page_url = if page_url.is_empty() {
            item.source_url.clone().unwrap_or_default()
        } else {
            page_url
        };
        if page_url.is_empty() {
            return Err(VideoError::Unsupported("条目缺少来源链接".to_string()));
        }
        // 只有旧单槽条目才回退顶层 media_url：多视频条目下载 v2 时若借用
        // 顶层（捕获时来自 v1）的直链，会把 v1 的内容存成 v2.mp4。
        let media_url = if legacy_slot {
            target.media_url.clone().or_else(|| item.media_url.clone())
        } else {
            target.media_url.clone()
        };
        let media_url = media_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(ToOwned::to_owned);

        // 同一条目只允许一个活跃租约，进程退出会释放 OS 文件锁。
        let files_dir = located.dir.join("files");
        std::fs::create_dir_all(&files_dir)
            .map_err(|error| VideoError::Other(format!("创建 files 目录失败：{error}")))?;
        let poster_missing = target
            .poster
            .as_deref()
            .map(|poster| located.dir.join(poster))
            .is_none_or(|path| !poster_file_usable(&path));
        if !legacy_slot || poster_missing {
            std::fs::create_dir_all(files_dir.join("videos"))
                .map_err(|error| VideoError::Other(format!("创建视频目录失败：{error}")))?;
        }
        let trash_dir = self.meta_path().join("trash").join(id);
        let download_lock = acquire_download_lock(self, id, &files_dir, &trash_dir)?;
        let workdir = &download_lock.workdir;
        drop(prepare);

        let result = (|| -> std::result::Result<VideoDownloadSummary, VideoError> {
            let mut sleeper = |duration: std::time::Duration| {
                let deadline = std::time::Instant::now() + duration;
                while !cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    let now = std::time::Instant::now();
                    if now >= deadline {
                        break;
                    }
                    std::thread::sleep(
                        (deadline - now).min(std::time::Duration::from_millis(20)),
                    );
                }
            };
            let downloaded = download::download_media_auto(
                tools,
                &page_url,
                media_url.as_deref(),
                &options.cookies,
                options.cookie_header.as_deref(),
                workdir,
                cancel,
                progress,
                &mut sleeper,
            )?;
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(VideoError::Cancelled);
            }
            download_lock.ensure_owner()?;
            // 下载完成即流式计算完整 SHA-256 与字节数，作为跨版本不变的内容身份。
            let (bytes, content_sha256) = sha256_file(&downloaded.path)?;
            let sha256 = content_sha256;
            let known_duration_ms = if downloaded.info.duration_ms > 0 {
                downloaded.info.duration_ms
            } else if target.duration_ms > 0 {
                target.duration_ms
            } else {
                item.duration_ms
            };
            let mut poster = poster_missing
                .then(|| {
                    extract_video_poster(
                        tools,
                        &downloaded.path,
                        workdir,
                        &target.id,
                        known_duration_ms,
                    )
                })
                .flatten()
                .and_then(|(rel, _, _)| {
                    let staged = workdir.join(rel.strip_prefix("files/")?);
                    let destination = located.dir.join(&rel);
                    Some((rel, MediaPart::new(staged), destination))
                });
            let mut part = download_lock.prepare_part(downloaded.path)?;

            let (_guard, mut item, latest_video, was_dirty) = loop {
                let guard = self.write_guard()?;
                let latest = self.locate(id)?;
                if latest.trashed || latest.dir != located.dir {
                    return Err(VideoError::Other("下载期间条目已移走".to_string()));
                }
                download_lock.ensure_owner()?;
                let item = read_item_json(&latest.dir)?;
                let latest_video = effective_videos(&item, latest.dir.join("video.json").is_file())
                    .into_iter()
                    .find(|video| video.id == target.id)
                    .filter(|video| video.page_url == target.page_url && video.media_url == target.media_url)
                    .ok_or_else(|| VideoError::Other("下载期间视频来源已变更".to_string()))?;
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(VideoError::Cancelled);
                }
                let was_dirty = self.mark_dirty()?;
                match part.publish(&target_path, |from, to| std::fs::rename(from, to)) {
                    Ok(()) => break (guard, item, latest_video, was_dirty),
                    Err(error) => {
                        self.finish_mutation(was_dirty)?;
                        if !part.needs_local_copy() {
                            return Err(VideoError::Other(format!("落盘失败：{error}")));
                        }
                        drop(guard);
                        download_lock.ensure_owner()?;
                        part.copy_for_publish(&target_path, &located.dir, &trash_dir, &download_lock.token)
                            .map_err(|error| VideoError::Other(format!("准备视频落盘失败：{error}")))?;
                        if let Some((_, staged, destination)) = &mut poster
                            && staged.copy_for_publish(destination, &located.dir, &trash_dir, &download_lock.token).is_err()
                        {
                            poster = None;
                        }
                        // 复制期间条目仍可被移动或修改。重新持锁核对后才可发布。
                    }
                }
            };

            // info json 是真源；没有它时，剪藏时已知的时长优先于探测兜底。
            let duration_ms = if downloaded.info.from_info_json && downloaded.info.duration_ms > 0 {
                downloaded.info.duration_ms
            } else if latest_video.duration_ms > 0 {
                latest_video.duration_ms
            } else if downloaded.info.duration_ms > 0 {
                downloaded.info.duration_ms
            } else {
                item.duration_ms
            };
            let width = if downloaded.info.width > 0 {
                downloaded.info.width
            } else {
                latest_video.width
            };
            let height = if downloaded.info.height > 0 {
                downloaded.info.height
            } else {
                latest_video.height
            };
            // 封面只在缺失或无效（不可解码/近黑）时补抽一帧；已有可用 item.cover 绝不覆盖。
            let poster_missing = latest_video
                .poster
                .as_deref()
                .map(|poster| located.dir.join(poster))
                .is_none_or(|path| !poster_file_usable(&path));
            let poster = poster.and_then(|(rel, staged, destination)| {
                (poster_missing && staged.publish(&destination, |from, to| std::fs::rename(from, to)).is_ok())
                    .then_some(rel)
            });
            item.schema_version = crate::model::VIDEO_ITEM_SCHEMA_VERSION.max(item.schema_version);
            let mut compat_platform: Option<String> = None;
            if item.videos.is_empty() {
                // 零迁移：旧单槽条目继续只走兼容字段。
                if item.kind == crate::api::ItemKind::Video {
                    item.bytes = bytes;
                    item.sha256 = sha256.clone();
                    item.ext = "mp4".to_string();
                }
                item.video_file = Some(target_rel.clone());
                item.duration_ms = duration_ms;
                if width > 0 && item.kind == crate::api::ItemKind::Video {
                    item.width = width;
                }
                if height > 0 && item.kind == crate::api::ItemKind::Video {
                    item.height = height;
                }
            } else if let Some(video) = item.videos.iter_mut().find(|video| video.id == target.id) {
                video.file = Some(target_rel.clone());
                if duration_ms > 0 {
                    video.duration_ms = duration_ms;
                }
                if width > 0 {
                    video.width = width;
                }
                if height > 0 {
                    video.height = height;
                }
                video.bytes = bytes;
                video.content_sha256 = Some(sha256.clone());
                video.content_bytes = Some(bytes);
                if let Some(poster_rel) = &poster {
                    video.poster = Some(poster_rel.clone());
                }
                compat_platform = Some(video.platform.clone());
                // 仅旧单槽（v0 / 无 videos 数组）同步顶层兼容字段；
                // 多视频条目下载 v2 时绝不能覆盖顶层单槽，否则列表摘要会串成 v2。
                if legacy_slot {
                    item.video_file = Some(target_rel.clone());
                    item.duration_ms = duration_ms;
                    if item.kind == crate::api::ItemKind::Video {
                        item.bytes = bytes;
                        item.sha256 = sha256.clone();
                        item.ext = "mp4".to_string();
                        if width > 0 {
                            item.width = width;
                        }
                        if height > 0 {
                            item.height = height;
                        }
                    }
                }
            }
            // 列表封面仅在缺失/文件无效时回填：优先已有/新抽的视频专属封面（与列表同源），
            // 绝不覆盖已有文章配图。
            backfill_cover_if_missing(&located.dir, &mut item, poster.as_deref(), &target);
            if item
                .platform
                .as_deref()
                .map(str::trim)
                .filter(|platform| !platform.is_empty())
                .is_none()
            {
                item.platform = compat_platform.filter(|platform| !platform.trim().is_empty());
            }
            crate::sync::mark_dirty_id(self, id)?;
            write_item_json(&located.dir, &item)?;
            self.db()?.update_fields(&item, false)?;
            self.finish_mutation(was_dirty)?;
            crate::sync::record_updated(self, &located.dir)?;
            let (poster_rel, cover_rel) = download_poster_metadata(&located.dir, &item, &target.id);

            Ok(VideoDownloadSummary {
                video_id: target.id.clone(),
                already_ready: false,
                bytes,
                sha256,
                duration_ms,
                width,
                height,
                path: target_path.clone(),
                poster: poster_rel,
                cover: cover_rel,
            })
        })();

        result
    }

    /// 删除指定条目的本地视频文件但完整保留封面、正文、高亮与来源链接，返回释放的字节数。
    pub(crate) fn delete_item_video_file(
        &self,
        id: &ItemId,
        video_id: Option<&str>,
    ) -> crate::api::Result<DeletedVideoFile> {
        let _guard = self.write_guard()?;
        self.delete_item_video_file_locked(id, video_id)
    }

    /// 释放网页剪藏下载的离线视频：写锁内逐个复核来源与排除规则，只删合格槽位。
    ///
    /// 与单条删除共用同一套原子更新逻辑；本地导入原片、实况伴生视频、共享引用与
    /// 来源不明视频即使在扫描后被篡改也不会被删除，并计入 `skipped_ineligible`。
    pub(crate) fn release_offline_video_targets(
        &self,
        targets: &[crate::api::VideoReleaseTarget],
    ) -> crate::api::Result<crate::api::VideoReleaseOutcome> {
        let _guard = self.write_guard()?;
        let mut outcome = crate::api::VideoReleaseOutcome::default();
        let mut seen = std::collections::HashSet::new();
        for target in targets {
            let video_id = target.video_id.trim();
            if video_id.is_empty() || !seen.insert((target.item_id.clone(), video_id.to_string())) {
                outcome.skipped_ineligible += 1;
                continue;
            }
            let located = match self.locate(&target.item_id) {
                Ok(located) => located,
                Err(crate::api::CoreError::NotFound(_)) => {
                    outcome.skipped_ineligible += 1;
                    continue;
                }
                Err(error) => {
                    outcome.failed += 1;
                    if outcome.error.is_none() {
                        outcome.error = Some(error.to_string());
                    }
                    continue;
                }
            };
            if located.trashed {
                outcome.skipped_ineligible += 1;
                continue;
            }
            let item = match read_item_json(&located.dir) {
                Ok(item) => item,
                Err(error) => {
                    outcome.failed += 1;
                    if outcome.error.is_none() {
                        outcome.error = Some(error.to_string());
                    }
                    continue;
                }
            };
            let slots = release_slots(&item, &located.dir);
            let Some(slot) = slots.iter().find(|slot| slot.id == video_id) else {
                outcome.skipped_ineligible += 1;
                continue;
            };
            if video_release_exclusion(&located.dir, &item, slot).is_some() {
                outcome.skipped_ineligible += 1;
                continue;
            }
            match self.delete_item_video_file_locked(&target.item_id, Some(video_id)) {
                Ok(deleted) => {
                    outcome.released_bytes = outcome.released_bytes.saturating_add(deleted.freed_bytes);
                    outcome.released_count += 1;
                    outcome
                        .released_targets
                        .push(crate::api::VideoReleaseTarget {
                            item_id: target.item_id.clone(),
                            video_id: video_id.to_string(),
                        });
                }
                Err(error) => {
                    outcome.failed += 1;
                    if outcome.error.is_none() {
                        outcome.error = Some(error.to_string());
                    }
                }
            }
        }
        Ok(outcome)
    }

    /// 调用方必须已持有图库写锁。
    pub(crate) fn delete_item_video_file_locked(
        &self,
        id: &ItemId,
        video_id: Option<&str>,
    ) -> crate::api::Result<DeletedVideoFile> {
        let located = self.locate(id)?;
        let was_dirty = self.mark_dirty()?;
        let mut item = read_item_json(&located.dir)?;
        let wanted = video_id.map(str::trim).filter(|s| !s.is_empty());

        let mut removed_rel: Option<String> = None;
        let mut freed: u64 = 0;
        let deleted_video_id: String;
        let first_video_id: String;

        if !item.videos.is_empty() {
            first_video_id = item.videos[0].id.clone();
            let slot_ix = match wanted {
                Some(vid) => item.videos.iter().position(|v| v.id == vid),
                None => item
                    .videos
                    .iter()
                    .position(|v| v.file.as_deref().is_some_and(|f| !f.trim().is_empty()))
                    .or(Some(0)),
            };
            let Some(ix) = slot_ix else {
                let _ = self.finish_mutation(was_dirty);
                return Err(crate::api::CoreError::NotFound(format!(
                    "条目 {id} 没有视频 {:?}",
                    wanted
                )));
            };
            deleted_video_id = item.videos[ix].id.clone();
            let slot_file = item.videos[ix].file.clone();
            let fallback_file = if slot_file.is_none() && (ix == 0 || wanted == Some("v0")) {
                item.video_file.clone()
            } else {
                None
            };
            let rel_opt = slot_file.or(fallback_file);
            if let Some(rel) = rel_opt {
                let mut check_slot = item.videos[ix].clone();
                if check_slot.file.is_none() {
                    check_slot.file = Some(rel.clone());
                }
                if let Some(protection) = video_release_exclusion(&located.dir, &item, &check_slot) {
                    let _ = self.finish_mutation(was_dirty);
                    return Err(protected_video_delete_error(protection));
                }
                removed_rel = Some(rel.clone());
                match remove_safe_video_file(&located.dir, &rel) {
                    Ok(bytes) => freed = bytes,
                    Err(error) => {
                        let _ = self.finish_mutation(was_dirty);
                        return Err(error);
                    }
                }
            }
            item.videos[ix].file = None;
            item.videos[ix].bytes = 0;
            // 同步旧单槽兼容指针：若指向刚删掉的文件则切换到其余已下载槽位或置空。
            if item.video_file.as_deref() == removed_rel.as_deref() || wanted.is_none() {
                item.video_file = item
                    .videos
                    .iter()
                    .find_map(|v| v.file.as_deref().filter(|f| !f.trim().is_empty()).map(str::to_string));
            }
            if item.kind == crate::api::ItemKind::Video {
                item.bytes = item.videos.iter().map(|v| v.bytes).sum();
            }
        } else {
            let legacy_id = effective_videos(&item, located.dir.join("video.json").is_file())
                .first()
                .map(|v| v.id.clone())
                .unwrap_or_else(|| "v0".to_string());
            first_video_id = legacy_id.clone();
            deleted_video_id = legacy_id;
            let rel = item
                .video_file
                .clone()
                .unwrap_or_else(|| "files/original.mp4".to_string());
            let mut check_slot = effective_videos(&item, located.dir.join("video.json").is_file())
                .into_iter()
                .next()
                .unwrap_or_default();
            check_slot.file = Some(rel.clone());
            if let Some(protection) = video_release_exclusion(&located.dir, &item, &check_slot) {
                let _ = self.finish_mutation(was_dirty);
                return Err(protected_video_delete_error(protection));
            }
            match remove_safe_video_file(&located.dir, &rel) {
                Ok(bytes) => freed = bytes,
                Err(error) => {
                    let _ = self.finish_mutation(was_dirty);
                    return Err(error);
                }
            }
            item.video_file = None;
            if item.kind == crate::api::ItemKind::Video {
                // 旧单槽释放前先把内容身份固化到 v0，避免本地 bytes 归零时丢失历史字节数。
                let legacy_sha = item.sha256.trim();
                item.videos = vec![crate::api::ItemVideo {
                    id: deleted_video_id.clone(),
                    page_url: item.source_url.clone().unwrap_or_default(),
                    platform: item.platform.clone().unwrap_or_default(),
                    poster: item.cover.clone(),
                    duration_ms: item.duration_ms,
                    width: item.width,
                    height: item.height,
                    content_sha256: (!legacy_sha.is_empty()).then(|| legacy_sha.to_string()),
                    content_bytes: (item.bytes > 0).then_some(item.bytes),
                    expected_bytes: item.expected_bytes,
                    ..Default::default()
                }];
                item.bytes = 0;
            }
        }

        crate::sync::mark_dirty_id(self, id)?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        crate::sync::record_updated(self, &located.dir)?;
        Ok(DeletedVideoFile {
            freed_bytes: freed,
            video_id: deleted_video_id,
            first_video_id,
        })
    }

    /// 清理指定条目在中断下载后残留的工作区、哨兵与 `.part` 临时文件。
    pub(crate) fn cleanup_item_video_partials(&self, ids: &[ItemId]) -> usize {
        let Ok(_guard) = self.write_guard() else {
            return 0;
        };
        let mut cleaned = 0usize;
        for id in ids {
            cleaned += self.clean_inactive_downloads(id);
        }
        cleaned
    }

    /// 维护打开与手动清缓存的调用方已持有图库写锁。
    pub(crate) fn recover_video_downloads(&self) {
        let Ok(entries) = std::fs::read_dir(download_cache_root(self.meta_path())) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir())
                && let Some(id) = entry.file_name().to_str()
            {
                self.clean_inactive_downloads(id);
            }
        }
    }

    fn clean_inactive_downloads(&self, id: &str) -> usize {
        let Ok(cache) = download_cache_item(self.meta_path(), id) else { return 0 };
        let Ok(Some(workdirs)) = reclaimable_download_workdirs(&cache, "") else { return 0 };
        let mut cleaned = 0;
        if let Ok(located) = self.locate(id) {
            cleaned += cleanup_partials_in_files_dir(&located.dir.join("files"));
        }
        for workdir in workdirs {
            cleaned += usize::from(std::fs::remove_dir_all(workdir).is_ok());
        }
        let _ = std::fs::remove_dir(cache);
        cleaned
    }
}

/// 统一视频槽位视图：`videos[]` 优先，旧单槽条目合成 `v0`，并为旧视频条目补上
/// `files/original.mp4` 兼容槽。供磁盘空间扫描与释放复核共用同一份槽位清单。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn release_slots(item: &ItemJson, item_dir: &std::path::Path) -> Vec<ItemVideo> {
    let mut slots = effective_videos(item, item_dir.join("video.json").is_file());
    if let Some(first) = slots.first_mut()
        && first
            .file
            .as_deref()
            .is_none_or(|file| file.trim().is_empty())
        && item.kind == crate::api::ItemKind::Video
        && item
            .video_file
            .as_deref()
            .is_none_or(|file| file.trim().is_empty())
    {
        let legacy = item_dir.join("files").join("original.mp4");
        if legacy.is_file() {
            first.file = Some("files/original.mp4".to_string());
        }
    }
    slots
}

/// 判断文件是否具有多个硬链接（共享引用）。跨平台可用；平台无法读取时保守返回 false。
#[cfg(not(target_family = "wasm"))]
fn has_multiple_hardlinks(path: &std::path::Path, meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = path;
        meta.nlink() > 1
    }
    #[cfg(windows)]
    {
        let _ = meta;
        windows_link_count(path).is_some_and(|links| links > 1)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, meta);
        false
    }
}

#[cfg(all(windows, not(target_family = "wasm")))]
fn windows_link_count(path: &std::path::Path) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(
            file: *mut core::ffi::c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut info: ByHandleFileInformation = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        GetFileInformationByHandle(file.as_raw_handle() as *mut core::ffi::c_void, &mut info)
    };
    (ok != 0).then_some(info.number_of_links)
}

/// 返回视频槽位不允许被「释放本地视频」删除的保护类别；`None` 表示可释放。
///
/// 严格排除：本地导入原片（有 `source_path`）、实况伴生视频（实况标记或 `live.*` 路径）、
/// 共享引用（`sources[]` 非空或文件存在多个硬链接）、来源不明（无任何网页来源字段）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn video_release_exclusion(
    item_dir: &std::path::Path,
    item: &ItemJson,
    slot: &ItemVideo,
) -> Option<crate::api::VideoProtection> {
    use crate::api::VideoProtection;
    if item.is_live_photo {
        return Some(VideoProtection::LiveCompanion);
    }
    let Some(rel) = slot
        .file
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Some(VideoProtection::UnknownOrigin);
    };
    if item.live_photo_video.as_deref().map(str::trim) == Some(rel)
        || std::path::Path::new(rel)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.to_ascii_lowercase().starts_with("live."))
    {
        return Some(VideoProtection::LiveCompanion);
    }
    if item
        .source_path
        .as_deref()
        .is_some_and(|path| !path.trim().is_empty())
    {
        return Some(VideoProtection::LocalOriginal);
    }
    let has_origin = [
        item.source_url.as_deref(),
        item.media_url.as_deref(),
        item.platform.as_deref(),
        Some(slot.page_url.as_str()),
        slot.media_url.as_deref(),
        Some(slot.platform.as_str()),
    ]
    .into_iter()
    .flatten()
    .any(|value| !value.trim().is_empty());
    if !has_origin {
        return Some(VideoProtection::UnknownOrigin);
    }
    if !item.sources.is_empty() {
        return Some(VideoProtection::SharedReference);
    }
    let rel_path = match validate_video_relative_path(rel) {
        Ok(path) => path,
        Err(_) => return Some(VideoProtection::UnknownOrigin),
    };
    let candidate = item_dir.join(&rel_path);
    let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
        return Some(VideoProtection::UnknownOrigin);
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Some(VideoProtection::UnknownOrigin);
    }
    if meta.len() == 0 {
        return Some(VideoProtection::UnknownOrigin);
    }
    if has_multiple_hardlinks(&candidate, &meta) {
        return Some(VideoProtection::SharedReference);
    }
    None
}

/// 受保护视频被旧单条「删除本地视频」路径请求删除时的统一拒绝错误。
#[cfg(not(target_family = "wasm"))]
fn protected_video_delete_error(protection: crate::api::VideoProtection) -> crate::api::CoreError {
    use crate::api::VideoProtection;
    let reason = match protection {
        VideoProtection::LocalOriginal => "本地导入唯一原片",
        VideoProtection::LiveCompanion => "实况伴生视频",
        VideoProtection::SharedReference => "共享引用文件",
        VideoProtection::UnknownOrigin => "来源不明视频",
    };
    crate::api::CoreError::Unsupported(format!("拒绝删除受保护的本地视频（{reason}）"))
}

/// 允许通过「删除本地视频」清理的媒体扩展名（大小写不敏感）。
#[cfg(not(target_family = "wasm"))]
const DELETABLE_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "ts", "m2ts", "mts", "avi", "flv", "wmv", "3gp", "ogv",
    "mpg", "mpeg",
];

#[cfg(not(target_family = "wasm"))]
fn is_deletable_video_extension(ext: &std::ffi::OsStr) -> bool {
    ext.to_str().is_some_and(|ext| {
        DELETABLE_VIDEO_EXTENSIONS
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
    })
}

/// 严格校验 `item.json` 中记录的相对视频路径：仅允许 `Component::Normal`，
/// 拒绝绝对路径、`..`、`.`、盘符前缀、反斜杠与空路径，且扩展名必须是视频媒体。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn validate_video_relative_path(rel: &str) -> crate::api::Result<PathBuf> {
    use crate::api::CoreError;
    use std::path::Component;
    let trimmed = rel.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Unsupported("拒绝删除空视频路径".to_string()));
    }
    let bytes = trimmed.as_bytes();
    // Unix 上 Path 不会把 `C:/x.mp4` 识别为 Prefix，这里跨端统一拒绝盘符前缀。
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除带盘符的视频路径：{rel}"
        )));
    }
    // 统一拒绝反斜杠，避免不同平台的分隔符解析差异绕过组件白名单。
    if trimmed.contains('\\') {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除非法视频路径：{rel}"
        )));
    }
    let path = std::path::Path::new(trimmed);
    if path.is_absolute() {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除绝对视频路径：{rel}"
        )));
    }
    let mut has_normal = false;
    for component in path.components() {
        match component {
            Component::Normal(part) if !part.is_empty() => has_normal = true,
            _ => {
                return Err(CoreError::Unsupported(format!(
                    "拒绝删除非法视频路径：{rel}"
                )));
            }
        }
    }
    if !has_normal {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除非法视频路径：{rel}"
        )));
    }
    if !path
        .extension()
        .is_some_and(is_deletable_video_extension)
    {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除非视频文件：{rel}"
        )));
    }
    Ok(path.to_path_buf())
}

/// 安全删除条目目录内的本地视频文件，返回释放的字节数。
///
/// 校验顺序：相对路径组件白名单 → 扩展名白名单 → `canonicalize` 真实路径必须严格
/// 位于条目目录（规范化后）内且同样为视频媒体文件 → 最后才 `remove_file`。
#[cfg(not(target_family = "wasm"))]
fn remove_safe_video_file(
    item_dir: &std::path::Path,
    rel: &str,
) -> crate::api::Result<u64> {
    use crate::api::CoreError;
    let rel_path = validate_video_relative_path(rel)?;
    let base = item_dir.canonicalize()?;
    let candidate = base.join(&rel_path);
    match std::fs::symlink_metadata(&candidate) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // 陈旧元数据指向已不存在的文件：路径与扩展名已通过校验，不报错。
            return Ok(0);
        }
        Err(error) => return Err(error.into()),
    }
    let real = std::fs::canonicalize(&candidate).map_err(|error| {
        CoreError::Unsupported(format!("拒绝删除无法解析的视频路径 {rel}：{error}"))
    })?;
    if real == base || !real.starts_with(&base) {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除越界视频路径：{rel}"
        )));
    }
    if !real
        .extension()
        .is_some_and(is_deletable_video_extension)
    {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除非视频文件：{rel}"
        )));
    }
    let metadata = std::fs::metadata(&real)?;
    if !metadata.is_file() {
        return Err(CoreError::Unsupported(format!(
            "拒绝删除非视频文件：{rel}"
        )));
    }
    let freed = metadata.len();
    std::fs::remove_file(&candidate)?;
    // 同步清掉同一目录下的半成品 `.part`（由已校验的相对路径派生，绝不越界）。
    let part = candidate.with_extension("mp4.part");
    if part != candidate && part.starts_with(&base) {
        let _ = std::fs::remove_file(&part);
    }
    Ok(freed)
}

/// 清理单个条目 `files/` 下的下载残片。调用方持有对应图库的写锁。
pub fn cleanup_partials_in_files_dir(files_dir: &std::path::Path) -> usize {
    let Ok(Some(workdirs)) = reclaimable_download_workdirs(files_dir, DOWNLOAD_WORKDIR_PREFIX) else {
        return 0;
    };
    let lock = files_dir.join(DOWNLOAD_LOCK_FILE);
    let mut cleaned = 0usize;
    for workdir in workdirs.into_iter().chain([files_dir.join(LEGACY_DOWNLOAD_WORKDIR)]) {
        if std::fs::remove_dir_all(&workdir).is_ok() {
            cleaned += 1;
        }
    }
    if lock.is_file() && std::fs::remove_file(&lock).is_ok() {
        cleaned += 1;
    }
    for dir in [files_dir.to_path_buf(), files_dir.join("videos")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if (name.ends_with(".part") || name.ends_with(".ytdl"))
                && path.is_file()
                && std::fs::remove_file(&path).is_ok()
            {
                cleaned += 1;
            }
        }
    }
    cleaned
}

/// 按 `video_id` 下载某个库里的视频（无界面调用入口，供 CLI / 后续 UI 使用）。
///
/// 与 [`Backend::download_video_at`](crate::api::Backend::download_video_at) 等价，
/// 区别是直接以图库目录为入参，内部临时打开库。
#[cfg(not(target_family = "wasm"))]
pub fn download_item_video(
    library_dir: impl AsRef<std::path::Path>,
    item_id: &str,
    video_id: &str,
    tools: &VideoToolset,
    options: &VideoDownloadOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(VideoDownloadEvent),
) -> std::result::Result<VideoDownloadSummary, VideoError> {
    let backend = Fullfold::open(library_dir)?;
    backend.download_item_video(item_id, video_id, tools, options, cancel, progress)
}

#[cfg(not(target_family = "wasm"))]
struct MediaPart {
    cached: PathBuf,
    local: Option<LocalMediaPart>,
}

#[cfg(not(target_family = "wasm"))]
struct LocalMediaPart {
    path: PathBuf,
    trash_path: PathBuf,
}

#[cfg(not(target_family = "wasm"))]
impl MediaPart {
    fn new(cached: PathBuf) -> Self {
        Self { cached, local: None }
    }

    fn needs_local_copy(&self) -> bool {
        self.local.is_none()
    }

    /// 仅在跨目录发布受限时走有界重试，调用方此时不持有图库锁。
    fn copy_for_publish(
        &mut self,
        target: &std::path::Path,
        item: &std::path::Path,
        trash: &std::path::Path,
        token: &str,
    ) -> std::io::Result<()> {
        let path = target.with_extension(format!("{token}.part"));
        let relative = path.strip_prefix(item).map_err(std::io::Error::other)?;
        let trash_path = trash.join(relative);
        let mut source = std::fs::File::open(&self.cached)?;
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        self.local = Some(LocalMediaPart { path, trash_path });
        std::io::copy(&mut source, &mut out)?;
        out.sync_all()
    }

    fn publish(
        &self,
        target: &std::path::Path,
        rename: impl FnOnce(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        // std::fs::rename 在 Windows 与 Unix 上都支持原子覆盖已有文件。
        let source = self.local.as_ref().map_or(&self.cached, |part| &part.path);
        rename(source, target)
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for LocalMediaPart {
    fn drop(&mut self) {
        for path in [&self.path, &self.trash_path] {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// 封面抽帧候选时间点（秒）：已知时长取 10% / 25% / 50%，未知时长取 1 / 2 / 5 秒；
/// 末尾统一补 0 秒兜底。过近的候选去重，避免同一位置重复调用 ffmpeg。
#[cfg(not(target_family = "wasm"))]
pub fn poster_frame_positions(duration_ms: u64) -> Vec<f64> {
    const FRACTIONS: [f64; 3] = [0.10, 0.25, 0.50];
    const FALLBACK_SECONDS: [f64; 3] = [1.0, 2.0, 5.0];
    const MIN_GAP_SECONDS: f64 = 0.05;
    let mut out: Vec<f64> = Vec::with_capacity(4);
    let mut push = |seconds: f64| {
        if seconds.is_finite()
            && seconds >= 0.0
            && !out.iter().any(|seen| (seen - seconds).abs() < MIN_GAP_SECONDS)
        {
            out.push((seconds * 1000.0).round() / 1000.0);
        }
    };
    if duration_ms > 0 {
        let total = duration_ms as f64 / 1000.0;
        for fraction in FRACTIONS {
            push(total * fraction);
        }
    } else {
        for seconds in FALLBACK_SECONDS {
            push(seconds);
        }
    }
    push(0.0);
    out
}

/// 封面帧亮度阈值：缩小到 ≤64px 后统计平均亮度、方差与暗像素占比。
#[cfg(not(target_family = "wasm"))]
const POSTER_TONE_MAX_EDGE: u32 = 64;
#[cfg(not(target_family = "wasm"))]
const POSTER_DARK_LUMA: f32 = 16.0;
#[cfg(not(target_family = "wasm"))]
const POSTER_NEAR_BLACK_MEAN_LUMA: f32 = 10.0;
#[cfg(not(target_family = "wasm"))]
const POSTER_NEAR_BLACK_VARIANCE: f32 = 25.0;
#[cfg(not(target_family = "wasm"))]
const POSTER_NEAR_BLACK_DARK_RATIO: f32 = 0.98;

/// 判断一帧是否近黑：暗像素占比 ≥98%，或平均亮度 ≤10 且方差 ≤25（整帧死黑）。
/// 视频抽帧与 macOS AVFoundation 封面兜底共用同一套阈值。
#[cfg(not(target_family = "wasm"))]
pub fn image_is_near_black(image: &image::DynamicImage) -> bool {
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return true;
    }
    let small = if width.max(height) > POSTER_TONE_MAX_EDGE {
        image.thumbnail(POSTER_TONE_MAX_EDGE, POSTER_TONE_MAX_EDGE)
    } else {
        image.clone()
    };
    let rgb = small.to_rgb8();
    let total = (rgb.width() as f32 * rgb.height() as f32).max(1.0);
    let mut sum = 0.0f32;
    let mut sum_sq = 0.0f32;
    let mut dark = 0usize;
    for pixel in rgb.pixels() {
        let [r, g, b] = pixel.0;
        let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
        sum += luma;
        sum_sq += luma * luma;
        if luma < POSTER_DARK_LUMA {
            dark += 1;
        }
    }
    let mean = sum / total;
    let variance = (sum_sq / total - mean * mean).max(0.0);
    let dark_ratio = dark as f32 / total;
    dark_ratio >= POSTER_NEAR_BLACK_DARK_RATIO
        || (mean <= POSTER_NEAR_BLACK_MEAN_LUMA && variance <= POSTER_NEAR_BLACK_VARIANCE)
}

/// 已有封面是否可用：文件存在、非空、可解码（AVIF/HEIC 无解码器时按非空文件放行）且非近黑。
#[cfg(not(target_family = "wasm"))]
fn poster_file_usable(path: &std::path::Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let non_empty = std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0);
    if !non_empty {
        return false;
    }
    if matches!(ext.as_str(), "avif" | "heic" | "heif") {
        return true;
    }
    image::open(path).is_ok_and(|image| !image_is_near_black(&image))
}

/// 按候选时间点依次抽帧，跳过近黑帧；返回首个可用画面（临时文件保留在 `temp` 供调用方落盘）。
#[cfg(not(target_family = "wasm"))]
fn pick_poster_frame(
    positions: &[f64],
    temp: &std::path::Path,
    mut capture: impl FnMut(f64, &std::path::Path) -> bool,
) -> Option<image::DynamicImage> {
    for &position in positions {
        if !capture(position, temp) {
            let _ = std::fs::remove_file(temp);
            continue;
        }
        let Ok(image) = image::open(temp) else {
            let _ = std::fs::remove_file(temp);
            continue;
        };
        if image.width() > 0 && image.height() > 0 && !image_is_near_black(&image) {
            return Some(image);
        }
        let _ = std::fs::remove_file(temp);
    }
    let _ = std::fs::remove_file(temp);
    None
}

/// 视频专属封面缺失或无效时补抽一帧到 `files/videos/<vid>.jpg`；跳过近黑帧，失败不影响下载结果。
///
/// 只在 `item.cover` 为空或文件无效时由调用方回填列表封面，绝不覆盖文章已有配图。
#[cfg(not(target_family = "wasm"))]
fn extract_video_poster(
    tools: &VideoToolset,
    input: &std::path::Path,
    files: &std::path::Path,
    video_id: &str,
    duration_ms: u64,
) -> Option<(String, u32, u32)> {
    if video_id != "v0" && !crate::api::valid_video_id(video_id) {
        return None;
    }
    let dir = files.join("videos");
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    let temp = files.join(".video-poster.tmp.jpg");
    let target = dir.join(format!("{video_id}.jpg"));
    let positions = poster_frame_positions(duration_ms);
    let chosen = pick_poster_frame(&positions, &temp, |position, output| {
        crate::util::child_command(&tools.ffmpeg)
            .args(["-loglevel", "error", "-y", "-ss", &format!("{position:.3}"), "-i"])
            .arg(input)
            .args(["-frames:v", "1"])
            .arg(output)
            .output()
            .is_ok_and(|result| result.status.success())
    })?;
    if std::fs::rename(&temp, &target).is_err() {
        let _ = std::fs::remove_file(&temp);
        return None;
    }
    Some((
        format!("files/videos/{video_id}.jpg"),
        chosen.width(),
        chosen.height(),
    ))
}

/// 视频槽位当前实际存在的封面相对路径：先看记录字段，再按 core 落盘约定兜底。
#[cfg(not(target_family = "wasm"))]
fn existing_video_poster_rel(dir: &std::path::Path, video: &ItemVideo) -> Option<String> {
    let recorded = video
        .poster
        .as_deref()
        .map(str::trim)
        .filter(|rel| !rel.is_empty() && !rel.contains("://") && !rel.starts_with("//"))
        .map(str::to_string);
    if let Some(rel) = recorded.as_ref()
        && dir.join(rel).is_file()
    {
        return Some(rel.clone());
    }
    let mut candidates: Vec<String> = Vec::new();
    if video.id == "v0" || video.id.trim().is_empty() {
        for ext in ["jpg", "jpeg", "png", "webp"] {
            candidates.push(format!("files/poster.{ext}"));
        }
    }
    if crate::api::valid_video_id(&video.id) {
        for ext in ["jpg", "png", "webp"] {
            candidates.push(format!("files/videos/{}.{ext}", video.id));
        }
    }
    candidates.into_iter().find(|rel| dir.join(rel).is_file())
}

/// 列表封面缺失或文件无效时，用视频专属封面回填 `item.cover`（绝不覆盖已有可用封面）。
#[cfg(not(target_family = "wasm"))]
fn backfill_cover_if_missing(
    dir: &std::path::Path,
    item: &mut ItemJson,
    extracted: Option<&str>,
    target: &ItemVideo,
) -> bool {
    let cover_missing = item
        .cover
        .as_deref()
        .map_or(true, |cover| !dir.join(cover).is_file());
    if !cover_missing {
        return false;
    }
    let candidate = item
        .videos
        .iter()
        .find_map(|video| existing_video_poster_rel(dir, video))
        .or_else(|| {
            extracted
                .map(str::trim)
                .filter(|rel| !rel.is_empty() && dir.join(rel).is_file())
                .map(str::to_string)
        })
        .or_else(|| existing_video_poster_rel(dir, target));
    if let Some(rel) = candidate {
        item.cover = Some(rel);
        true
    } else {
        false
    }
}

/// 下载完成回执所需的真实封面路径（视频专属封面 + 条目列表封面），全部按磁盘实文件核对。
#[cfg(not(target_family = "wasm"))]
fn download_poster_metadata(
    dir: &std::path::Path,
    item: &ItemJson,
    video_id: &str,
) -> (Option<String>, Option<String>) {
    let poster = item
        .videos
        .iter()
        .find(|video| video.id == video_id)
        .and_then(|video| existing_video_poster_rel(dir, video))
        .or_else(|| {
            if item.videos.is_empty() || video_id == "v0" {
                item.cover
                    .as_deref()
                    .map(str::trim)
                    .filter(|rel| !rel.is_empty() && dir.join(rel).is_file())
                    .map(str::to_string)
            } else {
                None
            }
        });
    let cover = item
        .cover
        .as_deref()
        .map(str::trim)
        .filter(|rel| !rel.is_empty() && dir.join(rel).is_file())
        .map(str::to_string);
    (poster, cover)
}

/// 抓封面：`data:` 内联图就地解码，`http(s)` 带来源页 Referer 下载。
#[cfg(not(target_family = "wasm"))]
fn fetch_poster(raw: &str, page_url: &str) -> std::result::Result<capture::DownloadedImage, String> {
    if raw.starts_with("data:") {
        return capture::decode_inline_base64(raw);
    }
    let referer = capture::effective_referer(raw, Some(page_url));
    capture::download_image(raw, referer.as_deref())
}

/// 流式计算文件 SHA-256 与字节数（复用核心库统一实现）。
#[cfg(not(target_family = "wasm"))]
fn sha256_file(path: &std::path::Path) -> std::result::Result<(u64, String), VideoError> {
    crate::util::sha256_file(path)
        .map_err(|error| VideoError::Other(format!("读取视频文件失败：{error}")))
}

pub(crate) const DOWNLOAD_LOCK_FILE: &str = ".download.lock";
pub(crate) const DOWNLOAD_WORKDIR_PREFIX: &str = ".video-dl-";
const DOWNLOAD_TOKEN_PREFIX: &str = "download";
pub(crate) const DOWNLOAD_OWNER_FILE: &str = "owner.lock";
pub(crate) const LEGACY_DOWNLOAD_WORKDIR: &str = ".video-dl";

#[cfg(not(target_family = "wasm"))]
pub(crate) fn download_cache_root(meta: &std::path::Path) -> PathBuf {
    meta.join("cache").join("video-downloads")
}

#[cfg(not(target_family = "wasm"))]
fn download_cache_item(meta: &std::path::Path, id: &str) -> crate::api::Result<PathBuf> {
    if !id.starts_with("cap_") || std::path::Path::new(id).file_name().and_then(|name| name.to_str()) != Some(id) {
        return Err(crate::api::CoreError::Corrupt(format!("条目 ID 无效：{id}")));
    }
    Ok(download_cache_root(meta).join(id))
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn invalidate_download_token(item: &std::path::Path) {
    let _ = std::fs::remove_file(item.join("files").join(DOWNLOAD_LOCK_FILE));
}

pub(crate) fn is_download_token(token: &str) -> bool {
    token.split_once('_').is_some_and(|(kind, id)| {
        kind == DOWNLOAD_TOKEN_PREFIX
            && id.len() == 26
            && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

pub(crate) fn download_owner_active(workdir: &std::path::Path) -> std::io::Result<bool> {
    use std::fs::{File, TryLockError};
    use std::io::ErrorKind;

    let owner = workdir.join(DOWNLOAD_OWNER_FILE);
    let lease = match File::options().write(true).open(owner) {
        Ok(lease) => lease,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    match lease.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// 某条目是否存在活跃下载租约（同时检查缓存工作区与条目 files/ 下工作目录）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn item_has_active_download(
    meta: &std::path::Path,
    id: &str,
    files_dir: &std::path::Path,
) -> bool {
    if let Ok(cache_item) = download_cache_item(meta, id)
        && let Ok(entries) = std::fs::read_dir(&cache_item)
    {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir())
                && entry.file_name().to_str().is_some_and(is_download_token)
                && !matches!(download_owner_active(&entry.path()), Ok(false))
            {
                return true;
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(files_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let is_workdir = name == LEGACY_DOWNLOAD_WORKDIR
                || name
                    .strip_prefix(DOWNLOAD_WORKDIR_PREFIX)
                    .is_some_and(is_download_token);
            if is_workdir
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
                && !matches!(download_owner_active(&entry.path()), Ok(false))
            {
                return true;
            }
        }
    }
    false
}

/// 接管和退出清理共用判活规则。哨兵缺失时也保护目录里仍持锁的任务。
fn reclaimable_download_workdirs(files: &std::path::Path, prefix: &str) -> std::io::Result<Option<Vec<PathBuf>>> {
    let entries = match std::fs::read_dir(files) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Some(Vec::new())),
        Err(error) => return Err(error),
    };
    let mut workdirs = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_str()
            .and_then(|name| name.strip_prefix(prefix))
            .is_some_and(is_download_token)
            && entry.file_type()?.is_dir()
        {
            let dir = entry.path();
            if download_owner_active(&dir)? {
                return Ok(None);
            }
            workdirs.push(dir);
        }
    }
    Ok(Some(workdirs))
}

/// 调用方持有图库写锁。先取得新租约，再发布哨兵中的 token。
#[cfg(not(target_family = "wasm"))]
fn acquire_download_lock<'a>(
    backend: &'a Fullfold,
    id: &str,
    files: &std::path::Path,
    trash_item: &std::path::Path,
) -> std::result::Result<DownloadLockGuard<'a>, VideoError> {
    use crate::api::CoreError;

    let cache = download_cache_item(backend.meta_path(), id)?;
    let Some(workdirs) = reclaimable_download_workdirs(&cache, "").map_err(CoreError::from)? else {
        return Err(VideoError::Other("该视频正在下载".into()));
    };
    if reclaimable_download_workdirs(files, DOWNLOAD_WORKDIR_PREFIX).map_err(CoreError::from)?.is_none() {
        return Err(VideoError::Other("该视频正在下载".into()));
    }
    cleanup_partials_in_files_dir(files);
    for workdir in workdirs {
        let _ = std::fs::remove_dir_all(workdir);
    }
    let token = new_id(DOWNLOAD_TOKEN_PREFIX);
    std::fs::create_dir_all(&cache).map_err(CoreError::from)?;
    let workdir = cache.join(&token);
    std::fs::create_dir(&workdir).map_err(CoreError::from)?;
    let acquire = || -> crate::api::Result<std::fs::File> {
        let lease = std::fs::File::create_new(workdir.join(DOWNLOAD_OWNER_FILE))?;
        lease.lock()?;
        atomic_write(&files.join(DOWNLOAD_LOCK_FILE), token.as_bytes())?;
        Ok(lease)
    };
    let lease = match acquire() {
        Ok(lease) => lease,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&workdir);
            return Err(error.into());
        }
    };
    Ok(DownloadLockGuard {
        backend,
        files: files.to_path_buf(),
        trash_files: trash_item.join("files"),
        cache,
        workdir,
        token,
        lease: Some(lease),
    })
}

#[cfg(not(target_family = "wasm"))]
struct DownloadLockGuard<'a> {
    backend: &'a Fullfold,
    files: PathBuf,
    trash_files: PathBuf,
    cache: PathBuf,
    workdir: PathBuf,
    token: String,
    lease: Option<std::fs::File>,
}

#[cfg(not(target_family = "wasm"))]
impl DownloadLockGuard<'_> {
    fn owns(&self, files: &std::path::Path) -> bool {
        std::fs::read(files.join(DOWNLOAD_LOCK_FILE))
            .is_ok_and(|owner| owner == self.token.as_bytes())
    }

    fn ensure_owner(&self) -> std::result::Result<(), VideoError> {
        if self.lease.is_some() && self.owns(&self.files) {
            Ok(())
        } else {
            Err(VideoError::Other("下载已被另一任务接管或条目已移走".into()))
        }
    }

    fn prepare_part(&self, source: PathBuf) -> std::result::Result<MediaPart, VideoError> {
        self.ensure_owner()?;
        let owned_source = source.strip_prefix(&self.workdir).is_ok_and(|relative| {
            !relative.as_os_str().is_empty()
                && relative.components().all(|part| matches!(part, std::path::Component::Normal(_)))
        });
        if !owned_source {
            return Err(VideoError::Other("下载产物位于任务工作目录之外".into()));
        }
        Ok(MediaPart::new(source))
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for DownloadLockGuard<'_> {
    fn drop(&mut self) {
        // Windows 先关闭句柄，再清理唯一的 token 目录。此时接管只会创建自己的目录。
        drop(self.lease.take());
        let _ = std::fs::remove_dir_all(&self.workdir);
        if let Ok(_guard) = self.backend.write_guard() {
            for files in [&self.files, &self.trash_files] {
                if self.owns(files) {
                    let _ = std::fs::remove_file(files.join(DOWNLOAD_LOCK_FILE));
                }
            }
            // 与下一任务创建所属条目缓存目录串行。
            let _ = std::fs::remove_dir(&self.cache);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::detect_platform;

    #[test]
    fn download_options_debug_redacts_cookie_header() {
        let options = super::VideoDownloadOptions {
            cookie_header: Some("auth_token=super-secret".into()),
            cookies: Vec::new(),
            force: true,
        };
        let text = format!("{options:?}");
        assert!(!text.contains("super-secret"), "调试输出不得包含 Cookie：{text}");
        assert!(text.contains("[REDACTED]"));
        assert!(text.contains("force: true"));
        let empty = super::VideoDownloadOptions::default();
        assert!(!format!("{empty:?}").contains("REDACTED"), "无 Cookie 时保持 None");
    }

    #[test]
    fn replace_file_atomic_replaces_without_deleting_first() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("v1.mp4");
        let part = dir.path().join("v1.mp4.part");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&part, b"new").unwrap();
        super::MediaPart::new(part.clone()).publish(&target, |from, to| std::fs::rename(from, to))
            .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!part.exists());
    }

    #[test]
    fn replace_file_atomic_falls_back_to_same_dir_copy_on_exdev() {
        let dir = tempfile::tempdir().unwrap();
        let item = dir.path().join("item");
        std::fs::create_dir(&item).unwrap();
        let target = item.join("v1.mp4");
        let cached = dir.path().join("transcoded.mp4");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&cached, b"new").unwrap();
        let mut part = super::MediaPart::new(cached.clone());
        let rename = |from: &std::path::Path, to: &std::path::Path| {
            if from.parent() == to.parent() {
                std::fs::rename(from, to)
            } else {
                Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices))
            }
        };
        assert!(part.publish(&target, rename).is_err());
        assert!(part.needs_local_copy());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        part.copy_for_publish(&target, &item, &dir.path().join("trash"), "fixture").unwrap();
        assert!(!part.needs_local_copy());
        let local = part.local.as_ref().unwrap().path.clone();
        assert_eq!(local.parent(), target.parent());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        part.publish(&target, rename).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!local.exists());
        assert!(cached.exists());
    }

    #[test]
    fn replace_file_atomic_failure_keeps_old_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("v1.mp4");
        let part = dir.path().join("v1.mp4.part");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&part, b"new").unwrap();
        let error = super::MediaPart::new(part.clone()).publish(&target, |_, _| {
            Err(std::io::Error::from_raw_os_error(5))
        })
        .expect_err("改名失败必须报错");
        assert_eq!(error.raw_os_error(), Some(5));
        assert_eq!(std::fs::read(&target).unwrap(), b"old", "旧播放文件必须保留");
        assert!(part.exists());
    }

    #[test]
    fn media_part_cleans_up_if_item_moves_before_publishing() {
        let root = tempfile::tempdir().unwrap();
        let item = root.path().join("item");
        let trash = root.path().join("trash");
        std::fs::create_dir(&item).unwrap();
        let target = item.join("video.mp4");
        let source = root.path().join("from-downloader");
        std::fs::write(&target, b"existing").unwrap();
        std::fs::write(&source, b"replacement").unwrap();
        let mut part = super::MediaPart::new(source);
        part.copy_for_publish(&target, &item, &trash, "fixture").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"existing");
        std::fs::rename(&item, &trash).unwrap();
        assert!(part.publish(&target, |from, to| std::fs::rename(from, to)).is_err());
        let abandoned = part.local.as_ref().unwrap().trash_path.clone();
        assert!(abandoned.exists());
        drop(part);
        assert!(!abandoned.exists());
        assert_eq!(std::fs::read(trash.join("video.mp4")).unwrap(), b"existing");
    }

    #[test]
    fn released_download_cannot_move_or_clean_up_its_replacement_artifacts() {
        use std::fs;

        let root = tempfile::tempdir().unwrap();
        let backend = crate::Fullfold::open(root.path()).unwrap();
        let id = "cap_lease_fixture";
        let item = root.path().join(id);
        let files = item.join("files");
        let trash = crate::meta_dir(root.path()).join("trash").join(id);
        fs::create_dir_all(&files).unwrap();
        let acquire = || {
            let _guard = backend.write_guard().unwrap();
            super::acquire_download_lock(&backend, id, &files, &trash).unwrap()
        };
        let mut old = acquire();
        let old_work = old.workdir.clone();
        let old_product = old_work.join("dl.mp4");
        fs::write(&old_product, b"stale task").unwrap();
        // 模拟仅释放 OS 文件锁，析构还没清理哨兵和目录。
        drop(old.lease.take());

        let current = acquire();
        let current_work = current.workdir.clone();
        assert_ne!(current_work, old_work);
        assert!(!old_work.exists());
        let current_product = current_work.join("dl.mp4");
        fs::write(&current_product, b"replacement task").unwrap();
        let target = files.join("original.mp4");
        assert!(old.prepare_part(old_product).is_err());
        assert!(old.prepare_part(current_product.clone()).is_err());
        drop(old);
        assert!(!old_work.exists());
        assert!(current.owns(&files));
        assert_eq!(backend.clean_inactive_downloads(id), 0);
        assert_eq!(fs::read(&current_product).unwrap(), b"replacement task");

        let part = current.prepare_part(current_product).unwrap();
        {
            let _guard = backend.write_guard().unwrap();
            current.ensure_owner().unwrap();
            part.publish(&target, |from, to| fs::rename(from, to)).unwrap();
        }
        drop(current);
        assert!(!current_work.exists());
        assert!(!files.join(super::DOWNLOAD_LOCK_FILE).exists());
        assert_eq!(fs::read(target).unwrap(), b"replacement task");
    }

    #[test]
    fn platform_detection_covers_frozen_targets() {
        assert_eq!(
            detect_platform("https://x.com/user/status/123").as_deref(),
            Some("x")
        );
        assert_eq!(
            detect_platform("https://twitter.com/user/status/123").as_deref(),
            Some("x")
        );
        assert_eq!(
            detect_platform("https://m.weibo.cn/detail/4890000000000000").as_deref(),
            Some("weibo")
        );
        assert_eq!(
            detect_platform("https://www.weibo.com/tv/show/1034:123").as_deref(),
            Some("weibo")
        );
        assert_eq!(
            detect_platform("https://www.xiaohongshu.com/explore/abc").as_deref(),
            Some("xiaohongshu")
        );
        assert_eq!(detect_platform("https://example.com/page"), None);
        assert_eq!(detect_platform("https://eviltwitter.com/x"), None);
        assert_eq!(detect_platform("not a url"), None);
    }

    #[test]
    fn poster_capture_positions_use_fractions_then_zero() {
        assert_eq!(
            super::poster_frame_positions(10_000),
            vec![1.0, 2.5, 5.0, 0.0],
            "已知时长优先 10% / 25% / 50% 并补 0 秒兜底"
        );
        assert_eq!(
            super::poster_frame_positions(0),
            vec![1.0, 2.0, 5.0, 0.0],
            "未知时长退回 1 / 2 / 5 秒"
        );
        // 极短视频按比例缩到毫秒精度，不出现重复候选（0 与过近候选自动去重）。
        let tiny = super::poster_frame_positions(100);
        assert!(!tiny.is_empty());
        assert!(tiny.windows(2).all(|pair| pair[0] != pair[1]));
        for window in tiny.windows(2) {
            assert!((window[1] - window[0]).abs() >= 0.05 || window[1] != window[0]);
        }
        assert!(super::poster_frame_positions(2_000).contains(&0.0));
    }

    #[test]
    fn near_black_frame_filter_skips_black_and_keeps_visible_content() {
        let black = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            320,
            180,
            image::Rgb([0, 0, 0]),
        ));
        assert!(super::image_is_near_black(&black), "纯黑帧必须判为近黑");
        let near_black = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            320,
            180,
            image::Rgb([8, 8, 8]),
        ));
        assert!(super::image_is_near_black(&near_black), "近黑帧必须跳过");
        let visible = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            320,
            180,
            image::Rgb([120, 140, 160]),
        ));
        assert!(!super::image_is_near_black(&visible), "正常画面必须保留");
        let gradient = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(
            320,
            180,
            |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 128]),
        ));
        assert!(!super::image_is_near_black(&gradient));
    }

    #[test]
    fn pick_poster_frame_skips_near_black_frames() {
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path().join("poster.jpg");
        let bright = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            160,
            90,
            image::Rgb([90, 130, 200]),
        ));
        let black = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            160,
            90,
            image::Rgb([0, 0, 0]),
        ));
        let mut seen = Vec::new();
        let chosen = super::pick_poster_frame(
            &[0.5, 2.5, 5.0],
            &temp,
            |position, output| {
                seen.push(position);
                let frame = if position <= 0.5 { &black } else { &bright };
                frame.save(output).is_ok()
            },
        );
        assert!(chosen.is_some(), "应跳过近黑帧并选中可见帧");
        assert_eq!(seen, vec![0.5, 2.5], "一旦命中可用帧就停止继续抽帧");
        assert!(temp.is_file());
        let picked = image::open(&temp).unwrap();
        assert!(!super::image_is_near_black(&picked));

        // 全部近黑：不返回封面帧，且清理临时文件。
        let temp2 = dir.path().join("poster-all-black.jpg");
        let none = super::pick_poster_frame(&[0.5, 2.5], &temp2, |_, output| {
            black.save(output).is_ok()
        });
        assert!(none.is_none(), "全黑候选不得当作封面");
        assert!(!temp2.exists(), "近黑候选临时文件必须清理");
    }

    #[test]
    fn download_poster_metadata_reports_real_video_and_cover_files() {
        use crate::api::{ItemVideo, Backend};
        let dir = tempfile::tempdir().unwrap();
        let backend = crate::backend::Fullfold::open_named(dir.path(), Some("vid-meta")).unwrap();
        let saved = backend
            .save_video_clipping(&super::VideoClippingRequest {
                page_url: "https://x.com/alice/status/888".to_string(),
                media_url: None,
                title: "封面回执".to_string(),
                poster: None,
                platform: Some("x".to_string()),
                captured_at: None,
                duration_ms: Some(5_000),
                expected_bytes: None,
                tags: Vec::new(),
                folders: Vec::new(),
                private_url: None,
            })
            .unwrap();
        let located = backend.locate(&saved.id).unwrap();
        let files = located.dir.join("files/videos");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("v1.webp"), b"poster").unwrap();
        let mut item = crate::model::read_item_json(&located.dir).unwrap();
        item.videos = vec![ItemVideo {
            id: "v1".into(),
            page_url: "https://x.com/alice/status/888".into(),
            platform: "x".into(),
            poster: Some("files/videos/v1.webp".into()),
            ..Default::default()
        }];
        item.cover = Some("files/cover-abc.webp".into());
        std::fs::write(located.dir.join("files/cover-abc.webp"), b"cover").unwrap();

        let (poster, cover) = super::download_poster_metadata(&located.dir, &item, "v1");
        assert_eq!(poster.as_deref(), Some("files/videos/v1.webp"));
        assert_eq!(cover.as_deref(), Some("files/cover-abc.webp"));

        // 记录字段悬空时按实际落盘文件名（.jpg|.png|.webp）兜底。
        let mut broken = item.clone();
        broken.videos[0].poster = Some("files/videos/missing.webp".into());
        std::fs::write(files.join("v1.jpg"), b"frame").unwrap();
        let (poster, _) = super::download_poster_metadata(&located.dir, &broken, "v1");
        assert_eq!(poster.as_deref(), Some("files/videos/v1.jpg"));

        // 多视频条目只回报本槽位真实封面，不把文章 cover 冒充视频封面。
        item.videos.push(ItemVideo {
            id: "v2".into(),
            page_url: "https://x.com/alice/status/888".into(),
            platform: "x".into(),
            ..Default::default()
        });
        let (v2_poster, cover) = super::download_poster_metadata(&located.dir, &item, "v2");
        assert_eq!(v2_poster, None);
        assert_eq!(cover.as_deref(), Some("files/cover-abc.webp"));
    }

    #[test]
    fn poster_file_usable_rejects_missing_corrupt_and_near_black_cover() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.jpg");
        assert!(!super::poster_file_usable(&missing));

        let corrupt = dir.path().join("corrupt.jpg");
        std::fs::write(&corrupt, b"not-an-image").unwrap();
        assert!(!super::poster_file_usable(&corrupt), "无法解码的封面视为无效");

        let black = dir.path().join("black.jpg");
        image::RgbImage::from_pixel(64, 36, image::Rgb([0, 0, 0]))
            .save(&black)
            .unwrap();
        assert!(!super::poster_file_usable(&black), "近黑帧封面视为无效");

        let bright = dir.path().join("bright.jpg");
        image::RgbImage::from_pixel(64, 36, image::Rgb([120, 160, 200]))
            .save(&bright)
            .unwrap();
        assert!(super::poster_file_usable(&bright), "有效静态封面必须放行");

        let avif = dir.path().join("frame.avif");
        std::fs::write(&avif, b"ftypavif-static-bytes").unwrap();
        assert!(super::poster_file_usable(&avif), "无解码器的 AVIF 非空文件按有效放行");
    }

    #[test]
    fn backfill_cover_keeps_existing_cover_and_replaces_missing() {
        use crate::api::Backend;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("files/videos")).unwrap();
        std::fs::write(dir.path().join("files/videos/v1.jpg"), b"frame").unwrap();
        std::fs::write(dir.path().join("files/cover.jpg"), b"article cover").unwrap();
        let v1 = crate::api::ItemVideo {
            id: "v1".into(),
            poster: Some("files/videos/v1.jpg".into()),
            ..Default::default()
        };
        let base = {
            let root = tempfile::tempdir().unwrap();
            let backend = crate::backend::Fullfold::open_named(root.path(), Some("vid-backfill")).unwrap();
            let saved = backend
                .save_video_clipping(&super::VideoClippingRequest {
                    page_url: "https://x.com/alice/status/889".to_string(),
                    title: "回填封面".to_string(),
                    platform: Some("x".to_string()),
                    ..Default::default()
                })
                .unwrap();
            let located = backend.locate(&saved.id).unwrap();
            let item = crate::model::read_item_json(&located.dir).unwrap();
            let _ = located;
            item
        };
        let mut item = base.clone();
        item.videos = vec![v1.clone()];
        item.cover = Some("files/cover.jpg".into());
        assert!(!super::backfill_cover_if_missing(
            dir.path(),
            &mut item,
            None,
            &v1
        ));
        assert_eq!(item.cover.as_deref(), Some("files/cover.jpg"), "已有可用配图封面绝不覆盖");

        item.cover = Some("files/cover-missing.jpg".into());
        assert!(super::backfill_cover_if_missing(
            dir.path(),
            &mut item,
            None,
            &v1
        ));
        assert_eq!(item.cover.as_deref(), Some("files/videos/v1.jpg"), "失效封面用视频专属封面回填");

        item.cover = None;
        assert!(super::backfill_cover_if_missing(
            dir.path(),
            &mut item,
            Some("files/videos/v1.jpg"),
            &v1
        ));
        assert_eq!(item.cover.as_deref(), Some("files/videos/v1.jpg"));
    }

    #[test]
    fn delete_video_file_frees_mp4_while_keeping_poster_and_content() {
        use crate::api::Backend;
        let dir = tempfile::tempdir().unwrap();
        let backend = crate::backend::Fullfold::open_named(dir.path(), Some("vid-trim")).unwrap();
        let saved = backend
            .save_video_clipping(&super::VideoClippingRequest {
                page_url: "https://x.com/alice/status/777".to_string(),
                media_url: None,
                title: "保留封面测试视频".to_string(),
                poster: None,
                platform: Some("x".to_string()),
                captured_at: None,
                duration_ms: Some(15_000),
                expected_bytes: Some(2048),
                tags: vec!["motion".to_string()],
                folders: Vec::new(),
                private_url: None,
            })
            .unwrap();
        let located = backend.locate(&saved.id).unwrap();
        let files = located.dir.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let poster = files.join("cover.jpg");
        std::fs::write(&poster, b"poster-bytes").unwrap();
        let mp4 = files.join("original.mp4");
        let payload = vec![0xABu8; 4096];
        std::fs::write(&mp4, &payload).unwrap();

        let mut item_json = crate::model::read_item_json(&located.dir).unwrap();
        item_json.cover = Some("files/cover.jpg".to_string());
        item_json.video_file = Some("files/original.mp4".to_string());
        item_json.bytes = payload.len() as u64;
        crate::model::write_item_json(&located.dir, &item_json).unwrap();
        backend.db().unwrap().update_fields(&item_json, false).unwrap();

        let deleted = backend
            .delete_item_video_file(&saved.id, None)
            .expect("删视频留封面应成功");
        assert_eq!(deleted.freed_bytes, 4096);
        assert_eq!(deleted.video_id, "v0");
        assert_eq!(deleted.first_video_id, "v0");
        assert!(!mp4.exists(), "本地视频本体必须被删除");
        assert!(poster.is_file(), "封面图必须完整保留");

        let after = backend.item(&saved.id).unwrap();
        assert_eq!(after.cover.as_deref(), Some("files/cover.jpg"));
        assert_eq!(after.video_file, None);
        assert_eq!(after.bytes, 0);
        assert_eq!(
            after.source_url.as_deref(),
            Some("https://x.com/alice/status/777")
        );
        assert_eq!(after.tags, vec!["motion".to_string()]);
        let state = backend.video_state_of(&saved.id).unwrap();
        assert!(!state.ready);
    }

    fn open_video_item(
        name: &str,
    ) -> (tempfile::TempDir, crate::backend::Fullfold, crate::api::ItemId) {
        use crate::api::Backend;
        let dir = tempfile::tempdir().unwrap();
        let backend = crate::backend::Fullfold::open_named(dir.path(), Some(name)).unwrap();
        let saved = backend
            .save_video_clipping(&super::VideoClippingRequest {
                page_url: format!("https://x.com/alice/status/{name}"),
                media_url: None,
                title: name.to_string(),
                poster: None,
                platform: Some("x".to_string()),
                captured_at: None,
                duration_ms: Some(5_000),
                expected_bytes: None,
                tags: Vec::new(),
                folders: Vec::new(),
                private_url: None,
            })
            .unwrap();
        (dir, backend, saved.id)
    }

    fn set_video_rel(backend: &crate::backend::Fullfold, id: &crate::api::ItemId, rel: &str) {
        let located = backend.locate(id).unwrap();
        let mut item = crate::model::read_item_json(&located.dir).unwrap();
        item.video_file = Some(rel.to_string());
        if let Some(first) = item.videos.first_mut() {
            first.file = None;
        }
        crate::model::write_item_json(&located.dir, &item).unwrap();
    }

    #[test]
    fn delete_video_file_rejects_parent_dir_and_absolute_paths() {
        use crate::api::Backend;
        let (dir, backend, id) = open_video_item("path-guard");
        let located = backend.locate(&id).unwrap();
        std::fs::create_dir_all(located.dir.join("files")).unwrap();

        let outside_rel = located.dir.parent().unwrap().join("outside.mp4");
        std::fs::write(&outside_rel, b"outside").unwrap();
        set_video_rel(&backend, &id, "../outside.mp4");
        let error = backend
            .delete_item_video_file(&id, None)
            .expect_err("../ 越界必须拒绝");
        assert!(error.to_string().contains("拒绝"), "{error}");
        assert_eq!(std::fs::read(&outside_rel).unwrap(), b"outside");

        let outside_abs = dir.path().join("absolute-outside.mp4");
        std::fs::write(&outside_abs, b"outside-abs").unwrap();
        let abs_rel = outside_abs.to_string_lossy().to_string();
        set_video_rel(&backend, &id, &abs_rel);
        let error = backend
            .delete_item_video_file(&id, None)
            .expect_err("绝对路径必须拒绝");
        assert!(error.to_string().contains("拒绝"), "{error}");
        assert_eq!(std::fs::read(&outside_abs).unwrap(), b"outside-abs");
        let after = backend.item(&id).unwrap();
        assert_eq!(after.video_file.as_deref(), Some(abs_rel.as_str()));
    }

    #[test]
    fn delete_video_file_rejects_symlink_escape() {
        let (dir, backend, id) = open_video_item("symlink-guard");
        let located = backend.locate(&id).unwrap();
        let files = located.dir.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let outside = dir.path().join("outside-target.mp4");
        std::fs::write(&outside, b"secret-video").unwrap();
        let link = files.join("original.mp4");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(&outside, &link).is_err() {
            eprintln!("跳过：当前 Windows 环境无创建符号链接权限");
            return;
        }
        set_video_rel(&backend, &id, "files/original.mp4");
        let error = backend
            .delete_item_video_file(&id, None)
            .expect_err("符号链接逃逸必须拒绝");
        assert!(error.to_string().contains("拒绝"), "{error}");
        assert_eq!(std::fs::read(&outside).unwrap(), b"secret-video");
        assert!(link.symlink_metadata().is_ok(), "逃逸符号链接本身不得被清理");
    }

    #[test]
    fn delete_video_file_rejects_non_video_files() {
        let (_dir, backend, id) = open_video_item("nonvideo-guard");
        let located = backend.locate(&id).unwrap();
        let files = located.dir.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let cover = files.join("cover.png");
        let content = files.join("content.md");
        std::fs::write(&cover, b"png").unwrap();
        std::fs::write(&content, b"# keep").unwrap();
        let item_json = located.dir.join("item.json");
        for rel in ["item.json", "files/cover.png", "files/content.md"] {
            set_video_rel(&backend, &id, rel);
            let error = backend
                .delete_item_video_file(&id, None)
                .expect_err("非视频文件必须拒绝");
            assert!(error.to_string().contains("拒绝"), "{rel}: {error}");
            assert!(item_json.is_file(), "item.json 必须保留");
            assert!(cover.is_file(), "封面必须保留");
            assert!(content.is_file(), "正文必须保留");
        }
    }

    #[test]
    fn delete_video_file_accepts_uppercase_video_extension() {
        use crate::api::Backend;
        let (_dir, backend, id) = open_video_item("upper-ext-guard");
        let located = backend.locate(&id).unwrap();
        let files = located.dir.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let mp4 = files.join("CLIP.MP4");
        std::fs::write(&mp4, b"video-bytes").unwrap();
        set_video_rel(&backend, &id, "files/CLIP.MP4");
        let deleted = backend.delete_item_video_file(&id, None).unwrap();
        assert_eq!(deleted.freed_bytes, 11);
        assert_eq!(deleted.video_id, "v0");
        assert_eq!(deleted.first_video_id, "v0");
        assert!(!mp4.exists());
    }

    #[test]
    fn delete_video_file_reports_actual_deleted_slot_for_multi_video_items() {
        use crate::api::{Backend, ItemVideo};
        let (_dir, backend, id) = open_video_item("multi-slot-delete");
        let located = backend.locate(&id).unwrap();
        let files = located.dir.join("files/videos");
        std::fs::create_dir_all(&files).unwrap();
        let v1 = files.join("v1.mp4");
        let v2 = files.join("v2.mp4");
        std::fs::write(&v1, b"v1-bytes").unwrap();
        std::fs::write(&v2, b"v2-bytes!").unwrap();
        let write_slots = |v1_file: Option<&str>, v2_file: Option<&str>| {
            let mut item = crate::model::read_item_json(&located.dir).unwrap();
            item.videos = vec![
                ItemVideo {
                    id: "v1".into(),
                    page_url: "https://x.com/alice/status/1".into(),
                    platform: "x".into(),
                    file: v1_file.map(str::to_string),
                    bytes: if v1_file.is_some() { 8 } else { 0 },
                    ..Default::default()
                },
                ItemVideo {
                    id: "v2".into(),
                    page_url: "https://x.com/alice/status/2".into(),
                    platform: "x".into(),
                    file: v2_file.map(str::to_string),
                    bytes: if v2_file.is_some() { 9 } else { 0 },
                    ..Default::default()
                },
            ];
            item.video_file = None;
            crate::model::write_item_json(&located.dir, &item).unwrap();
            backend.db().unwrap().update_fields(&item, false).unwrap();
        };

        // 1) 两槽均有文件：None 默认删除第一个有文件的 v1，并回传 v1。
        write_slots(Some("files/videos/v1.mp4"), Some("files/videos/v2.mp4"));
        let deleted = backend.delete_item_video_file(&id, None).unwrap();
        assert_eq!(deleted.video_id, "v1");
        assert_eq!(deleted.first_video_id, "v1");
        assert_eq!(deleted.freed_bytes, 8);
        assert!(!v1.exists() && v2.exists());
        let after = backend.item(&id).unwrap();
        assert!(after.videos[0].file.is_none());
        assert_eq!(after.videos[1].file.as_deref(), Some("files/videos/v2.mp4"));

        // 2) 仅第二槽有文件：None 默认回退删除 v2，并回传 v2。
        std::fs::write(&v2, b"v2-bytes!").unwrap();
        write_slots(None, Some("files/videos/v2.mp4"));
        let deleted = backend.delete_item_video_file(&id, None).unwrap();
        assert_eq!(deleted.video_id, "v2");
        assert_eq!(deleted.first_video_id, "v1");
        assert_eq!(deleted.freed_bytes, 9);
        assert!(!v2.exists());
        let after = backend.item(&id).unwrap();
        assert!(after.videos[0].file.is_none() && after.videos[1].file.is_none());

        // 3) 显式 Some(vid) 只删指定槽并回传该槽。
        std::fs::write(&v1, b"v1-bytes").unwrap();
        std::fs::write(&v2, b"v2-bytes!").unwrap();
        write_slots(Some("files/videos/v1.mp4"), Some("files/videos/v2.mp4"));
        let deleted = backend.delete_item_video_file(&id, Some("v2")).unwrap();
        assert_eq!(deleted.video_id, "v2");
        assert_eq!(deleted.first_video_id, "v1");
        assert_eq!(deleted.freed_bytes, 9);
        assert!(v1.exists() && !v2.exists());
        let after = backend.item(&id).unwrap();
        assert_eq!(after.videos[0].file.as_deref(), Some("files/videos/v1.mp4"));
        assert!(after.videos[1].file.is_none());
    }

    #[test]
    fn cleanup_partials_removes_workdir_lock_and_part_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("files");
        let videos = files.join("videos");
        let work = files.join(".video-dl");
        std::fs::create_dir_all(&videos).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("dl.mp4.part"), b"partial").unwrap();
        std::fs::write(files.join(".download.lock"), b"123").unwrap();
        std::fs::write(files.join("original.mp4.part"), b"partial").unwrap();
        std::fs::write(videos.join("v1.mp4.part"), b"partial").unwrap();
        std::fs::write(videos.join("v1.mp4"), b"complete").unwrap();
        std::fs::write(files.join("cover.jpg"), b"cover").unwrap();

        let removed = super::cleanup_partials_in_files_dir(&files);
        assert_eq!(removed, 4);
        assert!(!work.exists());
        assert!(!files.join(".download.lock").exists());
        assert!(!files.join("original.mp4.part").exists());
        assert!(!videos.join("v1.mp4.part").exists());
        assert!(videos.join("v1.mp4").is_file(), "已完成的视频不能误删");
        assert!(files.join("cover.jpg").is_file(), "封面不能误删");
    }
}
