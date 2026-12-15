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
use crate::util::{atomic_write, hex_lower, item_dir, move_dir, ms_to_rfc3339, new_id, now_ms, rfc3339_to_ms, STAGING_DIR};
#[cfg(not(target_family = "wasm"))]
use crate::{article, capture};
#[cfg(not(target_family = "wasm"))]
use sha2::{Digest, Sha256};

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
        VideoError::Other(error.to_string())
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
        let page_url = request.page_url.trim();
        if page_url.is_empty() || url::Url::parse(page_url).is_err() {
            return Err(VideoError::Unsupported("缺少合法的视频链接".to_string()));
        }
        let source_url_norm = article::normalize_url(Some(page_url));
        let tags = crate::util::normalize_tags(request.tags.iter().map(String::as_str));
        let folders = self.valid_capture_folders(&request.folders)?;
        if let Some(existing) = self.db()?.find_video_duplicate(&source_url_norm)? {
            // 重复秒存不白存：把这次的标签/文件夹并进已有条目。
            self.merge_video_meta(&existing, &tags, &folders)?;
            return Ok(VideoIntakeOutcome {
                id: existing,
                duplicate: true,
            });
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
            .or_else(|| detect_platform(page_url));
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
            .and_then(|raw| fetch_poster(raw, page_url).ok());

        let added_at = request
            .captured_at
            .as_deref()
            .and_then(rfc3339_to_ms)
            .unwrap_or_else(now_ms);
        let id = new_id("cap");
        let staging = self.meta_path().join(STAGING_DIR).join(&id);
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
            page_url: page_url.to_string(),
            media_url: media_url.clone(),
            platform: platform.clone().unwrap_or_default(),
            poster: cover.clone(),
            file: None,
            duration_ms: request.duration_ms.unwrap_or(0),
            width,
            height,
            bytes: 0,
            expected_bytes: request.expected_bytes,
            is_gif: false,
        }];
        let item = ItemJson {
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
            source_path: None,
            source_url: Some(page_url.to_string()),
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
            inline_images: Vec::new(),
            site_icon: None,
            render: None,
            read: false,
            read_progress: 0.0,
            highlights: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            exif: None,
            quiet_doc: None,
        };

        // 联网取封面已在上面完成；从这里开始才进入图库写锁，写盘 + 索引一并串行。
        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let mut moved = false;
        let result = (|| -> crate::api::Result<()> {
            std::fs::create_dir_all(staging.join("files"))?;
            if let Some(poster) = &poster {
                atomic_write(
                    &staging.join("files").join(format!("poster.{}", poster.ext)),
                    &poster.bytes,
                )?;
            }
            write_item_json(&staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(crate::api::CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            move_dir(&staging, &final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();

        if result.is_err() {
            let _ = std::fs::remove_dir_all(&staging);
            if moved {
                let _ = std::fs::remove_dir_all(&final_dir);
            }
        }
        let _ = self.finish_mutation(was_dirty);
        result?;
        Ok(VideoIntakeOutcome {
            id,
            duplicate: false,
        })
    }

    /// 重复秒存时把新标签/文件夹并进已有视频条目（不白存一次剪藏）。
    fn merge_video_meta(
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
        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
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
        let file = videos
            .iter()
            .filter_map(|video| video.file.as_deref())
            .map(|relative| located.dir.join(relative))
            .find(|path| path.is_file())
            .or_else(|| {
                // 历史条目可能只有 files/original.mp4 而没有 video_file 指针。
                let legacy = located.dir.join("files").join("original.mp4");
                legacy.is_file().then_some(legacy)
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
        // 0ms 反馈：先把「正在解析/下载」推给界面，再开始磁盘与网络工作。
        progress(VideoDownloadEvent::Phase(VideoPhase::Resolving));
        let legacy_slot = target.id == "v0";
        let target_rel = if legacy_slot {
            "files/original.mp4".to_string()
        } else {
            format!("files/videos/{}.mp4", target.id)
        };
        let target_path = located.dir.join(&target_rel);
        if !options.force && target_path.is_file() {
            let bytes = std::fs::metadata(&target_path)
                .map(|meta| meta.len())
                .unwrap_or(target.bytes);
            let sha256 = if item.kind == crate::api::ItemKind::Video {
                if !item.sha256.is_empty() && bytes == item.bytes {
                    item.sha256.clone()
                } else {
                    sha256_file(&target_path)?.1
                }
            } else {
                String::new()
            };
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

        // 同一条目同时只允许一个下载：哨兵文件防并发，崩溃遗留超过两小时自动失效。
        let files_dir = located.dir.join("files");
        let lock_path = files_dir.join(".download.lock");
        std::fs::create_dir_all(&files_dir)
            .map_err(|error| VideoError::Other(format!("创建 files 目录失败：{error}")))?;
        acquire_download_lock(&lock_path)?;
        let _guard = DownloadLockGuard {
            path: lock_path.clone(),
        };
        let workdir = files_dir.join(".video-dl");
        let _ = std::fs::remove_dir_all(&workdir);

        let result = (|| -> std::result::Result<VideoDownloadSummary, VideoError> {
            let downloaded = download::download_media_auto(
                tools,
                &page_url,
                media_url.as_deref(),
                &options.cookies,
                options.cookie_header.as_deref(),
                &workdir,
                cancel,
                progress,
                &mut std::thread::sleep,
            )?;
            // 原子落盘：同卷先写 .part 再改名；新视频目录按需创建。
            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| VideoError::Other(format!("创建视频目录失败：{error}")))?;
            }
            let part = target_path.with_extension("mp4.part");
            let _ = std::fs::remove_file(&part);
            // 复用原子替换：跨子目录 rename 遇到 EXDEV/EDEADLK（云同步目录）时
            // 自动回退同目录复制，避免把已下载好的文件丢在半路。
            replace_file_atomic_with(&downloaded.path, &part, |from, to| std::fs::rename(from, to))
                .map_err(|error| VideoError::Other(format!("移动下载文件失败：{error}")))?;
            let replaced = replace_file_atomic_with(&part, &target_path, |from, to| {
                std::fs::rename(from, to)
            });
            if let Err(error) = replaced {
                // 落盘失败时清掉 .part，旧播放文件保持不动。
                let _ = std::fs::remove_file(&part);
                return Err(VideoError::Other(format!("落盘失败：{error}")));
            }

            let bytes = std::fs::metadata(&target_path)
                .map(|meta| meta.len())
                .unwrap_or(0);
            // 文章内嵌视频跳过整文件 SHA-256 扫描；视频剪藏条目保留校验和。
            let sha256 = if item.kind == crate::api::ItemKind::Video {
                sha256_file(&target_path)?.1
            } else {
                String::new()
            };
            // info json 是真源；没有它时，剪藏时已知的时长优先于探测兜底。
            let duration_ms = if downloaded.info.from_info_json && downloaded.info.duration_ms > 0 {
                downloaded.info.duration_ms
            } else if target.duration_ms > 0 {
                target.duration_ms
            } else if downloaded.info.duration_ms > 0 {
                downloaded.info.duration_ms
            } else {
                item.duration_ms
            };
            let width = if downloaded.info.width > 0 {
                downloaded.info.width
            } else {
                target.width
            };
            let height = if downloaded.info.height > 0 {
                downloaded.info.height
            } else {
                target.height
            };
            // 封面只在缺失时补抽一帧；已有 item.cover 绝不覆盖。
            let poster_missing = target
                .poster
                .as_deref()
                .map(|poster| !located.dir.join(poster).is_file())
                .unwrap_or(true);
            let poster = if poster_missing {
                extract_video_poster(tools, &target_path, &files_dir, &target.id)
            } else {
                None
            };

            let _guard = self.write_guard()?;
            let was_dirty = self.mark_dirty()?;
            // 下载可能持续很久；重新读取，保留期间修改的文章、高亮和标签。
            item = read_item_json(&located.dir)?;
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
                if item.cover.is_none()
                    && let Some((poster_rel, _, _)) = &poster
                {
                    item.cover = Some(poster_rel.clone());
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
                if let Some((poster_rel, _, _)) = &poster {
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
                    if item.cover.is_none()
                        && let Some((poster_rel, _, _)) = &poster
                    {
                        item.cover = Some(poster_rel.clone());
                    }
                }
            }
            if item
                .platform
                .as_deref()
                .map(str::trim)
                .filter(|platform| !platform.is_empty())
                .is_none()
            {
                item.platform = compat_platform.filter(|platform| !platform.trim().is_empty());
            }
            write_item_json(&located.dir, &item)?;
            self.db()?.update_fields(&item, false)?;
            self.finish_mutation(was_dirty)?;

            Ok(VideoDownloadSummary {
                video_id: target.id.clone(),
                already_ready: false,
                bytes,
                sha256,
                duration_ms,
                width,
                height,
                path: target_path.clone(),
            })
        })();

        let _ = std::fs::remove_dir_all(&workdir);
        result
    }

    /// 删除指定条目的本地视频文件但完整保留封面、正文、高亮与来源链接，返回释放的字节数。
    pub(crate) fn delete_item_video_file(
        &self,
        id: &ItemId,
        video_id: Option<&str>,
    ) -> crate::api::Result<u64> {
        let located = self.locate(id)?;
        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let mut item = read_item_json(&located.dir)?;
        let wanted = video_id.map(str::trim).filter(|s| !s.is_empty());

        let mut removed_rel: Option<String> = None;
        let mut freed: u64 = 0;

        if !item.videos.is_empty() {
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
            let rel_opt = item.videos[ix].file.take().or_else(|| {
                (ix == 0 || wanted == Some("v0")).then(|| item.video_file.take()).flatten()
            });
            if let Some(rel) = rel_opt {
                removed_rel = Some(rel.clone());
                let abs = located.dir.join(&rel);
                if abs.is_file() {
                    freed = std::fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
                    std::fs::remove_file(&abs)?;
                }
                let part = abs.with_extension("mp4.part");
                let _ = std::fs::remove_file(&part);
            }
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
                if item.video_file.is_none() {
                    item.sha256.clear();
                }
            }
        } else {
            let rel = item
                .video_file
                .take()
                .unwrap_or_else(|| "files/original.mp4".to_string());
            let abs = located.dir.join(&rel);
            if abs.is_file() {
                freed = std::fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
                std::fs::remove_file(&abs)?;
            }
            let part = abs.with_extension("mp4.part");
            let _ = std::fs::remove_file(&part);
            if item.kind == crate::api::ItemKind::Video {
                item.bytes = 0;
                item.sha256.clear();
            }
        }

        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        Ok(freed)
    }

    /// 清理指定条目在中断下载后残留的 `.video-dl/`、`.download.lock` 与 `.part` 临时文件。
    pub(crate) fn cleanup_item_video_partials(&self, ids: &[ItemId]) -> usize {
        let mut cleaned = 0usize;
        for id in ids {
            let Ok(located) = self.locate(id) else {
                continue;
            };
            let files_dir = located.dir.join("files");
            cleaned += cleanup_partials_in_files_dir(&files_dir);
        }
        cleaned
    }
}

/// 清理单个条目 `files/` 目录下的临时下载工作区与 `.part` 残片（纯文件系统操作，可单测）。
pub fn cleanup_partials_in_files_dir(files_dir: &std::path::Path) -> usize {
    let mut cleaned = 0usize;
    let workdir = files_dir.join(".video-dl");
    if workdir.exists() && std::fs::remove_dir_all(&workdir).is_ok() {
        cleaned += 1;
    }
    let lock = files_dir.join(".download.lock");
    if lock.is_file() && std::fs::remove_file(&lock).is_ok() {
        cleaned += 1;
    }
    for dir in [files_dir.to_path_buf(), files_dir.join("videos")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_part = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".part") || n.ends_with(".ytdl"));
            if is_part && path.is_file() && std::fs::remove_file(&path).is_ok() {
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

/// 原子替换目标文件：绝不先删旧文件，失败时旧文件保持可用。
///
/// - Unix：直接 `rename`（同目录覆盖是原子的）；EXDEV / EDEADLK 时退化为
///   同目录复制到临时名再原子改名。
/// - Windows：目标已存在时先把旧文件改成备份再换入，失败恢复旧文件。
#[cfg(not(target_family = "wasm"))]
fn replace_file_atomic_with(
    part: &std::path::Path,
    target: &std::path::Path,
    rename: impl Fn(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        if target.exists() {
            let backup = target.with_extension("replace.bak");
            let _ = std::fs::remove_file(&backup);
            rename(target, &backup)?;
            match rename(part, target) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&backup);
                    Ok(())
                }
                Err(error) => {
                    // 换入失败：把旧文件恢复原位，绝不留下半替换状态。
                    let _ = rename(&backup, target);
                    Err(error)
                }
            }
        } else {
            rename(part, target)
        }
    }
    #[cfg(not(windows))]
    {
        match rename(part, target) {
            Ok(()) => Ok(()),
            Err(error) if is_cross_device(&error) || is_deadlock(&error) => {
                let tmp = target.with_extension("replace.tmp");
                let _ = std::fs::remove_file(&tmp);
                std::fs::copy(part, &tmp)?;
                match rename(&tmp, target) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(part);
                        Ok(())
                    }
                    Err(error) => {
                        let _ = std::fs::remove_file(&tmp);
                        Err(error)
                    }
                }
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(not(windows))]
#[cfg(not(target_family = "wasm"))]
fn is_cross_device(error: &std::io::Error) -> bool {
    // EXDEV 在三端 Unix 都是 18。
    error.raw_os_error() == Some(18)
}

#[cfg(not(windows))]
#[cfg(not(target_family = "wasm"))]
fn is_deadlock(error: &std::io::Error) -> bool {
    // 云同步目录（File Provider）偶发 EDEADLK：Linux 35，macOS 11。
    #[cfg(target_os = "linux")]
    {
        error.raw_os_error() == Some(35)
    }
    #[cfg(not(target_os = "linux"))]
    {
        error.raw_os_error() == Some(11)
    }
}

/// 视频专属封面缺失时补抽一帧到 `files/videos/<vid>.jpg`；失败不影响下载结果。
///
/// 只在 `item.cover` 为空时由调用方回填列表封面，绝不覆盖文章已有配图。
#[cfg(not(target_family = "wasm"))]
fn extract_video_poster(
    tools: &VideoToolset,
    input: &std::path::Path,
    files: &std::path::Path,
    video_id: &str,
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
    for position in ["1", "0"] {
        let result = crate::util::child_command(&tools.ffmpeg)
            .args(["-loglevel", "error", "-y", "-ss", position, "-i"])
            .arg(input)
            .args(["-frames:v", "1"])
            .arg(&temp)
            .output()
            .is_ok_and(|output| output.status.success());
        let size = image::open(&temp).ok().map(|image| (image.width(), image.height()));
        if result
            && let Some((width, height)) = size
            && std::fs::rename(&temp, &target).is_ok()
        {
            return Some((format!("files/videos/{video_id}.jpg"), width, height));
        }
        let _ = std::fs::remove_file(&temp);
    }
    None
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

/// 流式计算文件 SHA-256 与字节数。
#[cfg(not(target_family = "wasm"))]
fn sha256_file(path: &std::path::Path) -> std::result::Result<(u64, String), VideoError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|error| VideoError::Other(format!("读取视频文件失败：{error}")))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut bytes = 0u64;
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|error| VideoError::Other(format!("读取视频文件失败：{error}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        bytes += read as u64;
    }
    Ok((bytes, hex_lower(&hasher.finalize())))
}

/// 下载哨兵：已存在且不超过两小时视为正在下载；超时视为崩溃遗留直接接管。
#[cfg(not(target_family = "wasm"))]
fn acquire_download_lock(path: &std::path::Path) -> std::result::Result<(), VideoError> {
    use std::time::Duration;
    if let Ok(metadata) = std::fs::metadata(path) {
        let stale = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .map(|elapsed| elapsed > Duration::from_secs(2 * 60 * 60))
            .unwrap_or(true);
        if !stale {
            return Err(VideoError::Other("该视频正在下载".to_string()));
        }
        let _ = std::fs::remove_file(path);
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(|_| ())
        .map_err(|error| VideoError::Other(format!("创建下载哨兵失败：{error}")))
}

#[cfg(not(target_family = "wasm"))]
struct DownloadLockGuard {
    path: PathBuf,
}

#[cfg(not(target_family = "wasm"))]
impl Drop for DownloadLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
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
        super::replace_file_atomic_with(&part, &target, |from, to| std::fs::rename(from, to))
            .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!part.exists());
    }

    #[cfg(not(windows))]
    #[test]
    fn replace_file_atomic_falls_back_to_same_dir_copy_on_exdev() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("v1.mp4");
        let part = dir.path().join("v1.mp4.part");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&part, b"new").unwrap();
        let result = super::replace_file_atomic_with(&part, &target, |from, to| {
            if from == part {
                Err(std::io::Error::from_raw_os_error(18))
            } else {
                std::fs::rename(from, to)
            }
        });
        result.expect("EXDEV 必须回退同目录复制");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!part.exists(), "回退成功后临时 part 必须清理");
    }

    #[test]
    fn replace_file_atomic_failure_keeps_old_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("v1.mp4");
        let part = dir.path().join("v1.mp4.part");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&part, b"new").unwrap();
        let error = super::replace_file_atomic_with(&part, &target, |_, _| {
            Err(std::io::Error::from_raw_os_error(5))
        })
        .expect_err("改名失败必须报错");
        assert_eq!(error.raw_os_error(), Some(5));
        assert_eq!(std::fs::read(&target).unwrap(), b"old", "旧播放文件必须保留");
        assert!(part.exists());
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

        let freed = backend
            .delete_item_video_file(&saved.id, None)
            .expect("删视频留封面应成功");
        assert_eq!(freed, 4096);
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
