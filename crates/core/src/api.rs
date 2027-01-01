//! `docs/CORE-API.md` 描述的冻结接口。
//!
//! 本文件只声明契约，不含实现；签名与文档保持一致，改动需主控同意。

use std::path::PathBuf;

use crate::template::ClipTemplate;

/// 单条素材的稳定 ID，形如 `cap_01j9x2k4m8q0r3s5t7v9w1y3z4`。
pub type ItemId = String;
/// 文件夹 ID，形如 `fld_01j9x2k4m8q0r3s5t7v9w1y3z4`。
pub type FolderId = String;

/// 条目状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemStatus {
    /// 收件箱：新捕获，待整理。
    Inbox,
    /// 已整理：处理过、仍在日常使用；旧数据缺省为此状态。
    #[default]
    Filed,
    /// 归档：收起来，不出现在「全部」。
    Archived,
}

impl ItemStatus {
    /// `item.json` 与索引中的字符串。
    pub(crate) fn as_json(self) -> &'static str {
        match self {
            ItemStatus::Inbox => "inbox",
            ItemStatus::Filed => "filed",
            ItemStatus::Archived => "archived",
        }
    }

    /// 解析持久化字符串；缺失或无法识别都按 `Filed`。
    pub(crate) fn from_json(value: Option<&str>) -> Self {
        match value {
            Some("inbox") => ItemStatus::Inbox,
            Some("archived") => ItemStatus::Archived,
            _ => ItemStatus::Filed,
        }
    }
}

/// 条目类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemKind {
    /// 图片。
    #[default]
    Image,
    /// 文章。
    Article,
    /// 视频剪藏：网页视频只存封面与元数据，手动下载后才可离线播放；归入剪藏空间。
    Video,
}

impl ItemKind {
    /// `item.json` 与索引中的字符串。
    pub(crate) fn as_json(self) -> &'static str {
        match self {
            ItemKind::Image => "image",
            ItemKind::Article => "article",
            ItemKind::Video => "video",
        }
    }

    /// 解析持久化字符串；缺失或无法识别都按 `Image`。
    pub(crate) fn from_json(value: Option<&str>) -> Self {
        match value {
            Some("article") => ItemKind::Article,
            Some("video") => ItemKind::Video,
            _ => ItemKind::Image,
        }
    }
}

/// 侧栏空间过滤：分离「图库」与「网页剪藏」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeFilter {
    /// 图库：图片素材（`kind == Image`）。
    #[default]
    Gallery,
    /// 网页剪藏：网页文章与视频剪藏（`kind == Article | Video`）。
    Clips,
}

/// 文章内的一条划词高亮与批注。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Highlight {
    /// 高亮唯一 ID，形如 `hl_...`。
    pub id: String,
    /// Markdown 源码中的起始 UTF-8 字节偏移。
    ///
    /// `start == end == 0` 表示只在网页快照里命中、尚未锚定到纯净正文。
    pub start: usize,
    /// Markdown 源码中的结束 UTF-8 字节偏移。
    pub end: usize,
    /// 选中时的原文快照，用于定位兜底与标注列表展示。
    pub quote: String,
    /// 颜色名称：`yellow` | `red` | `green` | `blue` | `purple` | `gray` | `orange` | `pink`。
    #[serde(default = "default_highlight_color")]
    pub color: String,
    /// 绘制样式：`highlight` | `underline` | `wavy`；缺失按高亮解析。
    #[serde(default, skip_serializing_if = "crate::highlight::HighlightStyle::is_default")]
    pub style: crate::highlight::HighlightStyle,
    /// 可选批注文字。
    #[serde(default)]
    pub note: String,
    /// 创建时间，unix 毫秒。
    #[serde(default)]
    pub created_at: i64,
    /// 引文前 32 个字符的纯文本语境，用于跨视图/正文改动后的重锚。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// 引文后 32 个字符的纯文本语境。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

fn default_highlight_color() -> String {
    crate::highlight::DEFAULT_HIGHLIGHT_COLOR.to_string()
}

/// 图片上的一条自由标注；`x` / `y` 是相对原图显示矩形的归一化坐标（0.0–1.0）。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImageNote {
    /// 标注稳定 ID，形如 `mn_...`。
    #[serde(default)]
    pub id: String,
    /// 相对原图宽度的横向比例（0.01–0.99）。
    #[serde(default)]
    pub x: f32,
    /// 相对原图高度的纵向比例（0.01–0.99）。
    #[serde(default)]
    pub y: f32,
    /// 标注文字。
    #[serde(default)]
    pub text: String,
    /// 创建时间，unix 毫秒。
    #[serde(default)]
    pub created_at: i64,
    /// 最近修改时间，unix 毫秒；未修改过为 0（省略写入）。
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub updated_at: i64,
}

/// 视频时间线上的一条笔记；`at_ms` 是相对视频开头的毫秒位置。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VideoNote {
    /// 笔记稳定 ID，形如 `mn_...`。
    #[serde(default)]
    pub id: String,
    /// 所属视频的稳定 ID；旧数据缺省为 `v0`。
    #[serde(default)]
    pub video_id: String,
    /// 视频时间点（毫秒，从 0 开始）。
    #[serde(default)]
    pub at_ms: u64,
    /// 笔记文字。
    #[serde(default)]
    pub text: String,
    /// 创建时间，unix 毫秒。
    #[serde(default)]
    pub created_at: i64,
    /// 最近修改时间，unix 毫秒；未修改过为 0（省略写入）。
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub updated_at: i64,
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

/// 与本地 Quiet 文档的关联和同步指针；只有文章条目会出现。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuietDoc {
    /// Quiet 库显示名（如 `doc`）。
    pub library: String,
    /// Quiet 库根绝对路径；调用 CLI 时作为 `--library`。
    pub library_path: String,
    /// 文档在库内的路径（如 `doc/inbox/标题.xml`）。
    pub path: String,
    /// 最近一次已同步的 Quiet rev；空串表示还没有同步过。
    pub last_rev: String,
    /// 最近一次版本快照时间，unix 毫秒。
    pub last_synced_at: i64,
    /// 已推到 Quiet 的批注所属高亮 ID（只推新增，不重复）。
    pub synced_note_ids: Vec<String>,
    /// 推送失败的待推批注队列，下次启动重试。
    pub pending: Vec<QuietPendingComment>,
    /// Quiet 侧存在、但还没应用到正文的新版本 rev；空串表示没有待应用改动。
    pub pending_remote_rev: String,
    /// 已推送到 Quiet 的批注：高亮 ID → Quiet 批注线程。
    pub comment_ids: std::collections::BTreeMap<String, QuietCommentSync>,
    /// 明确不推送的历史批注高亮 ID（导出时未勾选「附带高亮」等）。
    pub excluded_note_ids: Vec<String>,
}

/// 一条已推送到 Quiet 的批注：线程 ID + 首条回复 ID。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct QuietCommentSync {
    /// Quiet 批注线程 ID（`quiet comment` 输出的 `added.id`）。
    pub comment_id: String,
    /// 线程首条回复 ID（编辑批注文字要带 `--reply`）。
    #[serde(default)]
    pub reply_id: String,
    /// 上次成功推送的批注文字，用于判断本地是否改过。
    #[serde(default)]
    pub note: String,
}

/// 待推批注的操作类型：新增 / 修改文字 / 删除。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuietNoteOp {
    /// 在 Quiet 新建一条批注。
    #[default]
    Add,
    /// 修改已推送批注的文字。
    Update,
    /// 删除已推送的批注线程。
    Delete,
}

/// 一条待推送到 Quiet 的批注操作。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QuietPendingComment {
    /// 来源高亮 ID。
    pub highlight_id: String,
    /// 选中时的原文快照，用于 quote 锚定。
    pub quote: String,
    /// 批注文字。
    pub note: String,
    /// 创建时间，unix 毫秒。
    #[serde(default)]
    pub created_at: i64,
    /// 操作类型；旧 `item.json` 缺省按新增处理。
    #[serde(default)]
    pub op: QuietNoteOp,
    /// 已推送的 Quiet 批注线程 ID（update / delete 用）。
    #[serde(default)]
    pub comment_id: String,
}

/// 批注推送结果回写：已同步 ID、Quiet 批注线程、待推队列与 rev 指针。
#[derive(Debug, Clone, Default)]
pub struct QuietNoteReport {
    /// 推送成功、可记为已同步的高亮 ID。
    pub synced_ids: Vec<String>,
    /// 新增成功的批注线程（高亮 ID → 线程与回复 ID）。
    pub comment_links: Vec<(String, QuietCommentSync)>,
    /// 已在 Quiet 删除、需要忘掉线程映射的高亮 ID。
    pub forget_links: Vec<String>,
    /// 已在 Quiet 删除、需要忘掉「已同步」记账的高亮 ID。
    pub forget_synced: Vec<String>,
    /// 推送失败的待推队列（按操作类型）。
    pub pending: Vec<QuietPendingComment>,
    /// 最后一次推送产生的新 rev；推送成功才推进指针。
    pub new_rev: Option<String>,
}

/// 把 Quiet 最新正文写回本地后的结果。
#[derive(Debug, Clone)]
pub struct QuietApplyOutcome {
    /// 刷新后的条目（含重锚后的高亮与最新同步指针）。
    pub item: Item,
    /// 写回前自动备份的本地正文快照。
    pub backup: QuietVersion,
}

/// 启动扫描用：一条已关联 Quiet 的条目。
#[derive(Debug, Clone)]
pub struct QuietLinkedItem {
    /// 条目 ID。
    pub id: ItemId,
    /// 标题。
    pub title: String,
    /// 关联与同步状态。
    pub doc: QuietDoc,
}

/// 条目目录 `versions/` 下的一份 Quiet 快照。
#[derive(Debug, Clone)]
pub struct QuietVersion {
    /// 版本文件名（相对 `versions/`，只读查看时原样传回）。
    pub file: String,
    /// 快照对应的 Quiet rev。
    pub rev: String,
    /// 快照时间，unix 毫秒。
    pub synced_at: i64,
    /// 文件字节数。
    pub bytes: u64,
    /// 快照来源文档路径。
    pub doc: String,
}

/// 核心库错误。界面只按这五类给出提示。
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// 条目、文件夹或库不存在。
    #[error("找不到：{0}")]
    NotFound(String),
    /// 文件系统读写失败。
    #[error("读写失败：{0}")]
    Io(#[from] std::io::Error),
    /// 格式或能力不支持，例如 RAW / HEIC。
    #[error("不支持：{0}")]
    Unsupported(String),
    /// 数据损坏，例如无法解析的 `item.json` 或索引。
    #[error("数据损坏：{0}")]
    Corrupt(String),
    /// 库正被其它写操作占用。
    #[error("库被占用：{0}")]
    Locked(String),
    /// 长任务被调用方取消（例如 Quiet 大库扫描）。
    #[error("已取消")]
    Canceled,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
struct CloudSyncRequestError {
    message: String,
    auth_failed: bool,
    retry_after: Option<std::time::Duration>,
}

impl CoreError {
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn cloud_sync_request(
        message: String,
        kind: std::io::ErrorKind,
        auth_failed: bool,
        retry_after: Option<std::time::Duration>,
    ) -> Self {
        Self::Io(std::io::Error::new(
            kind,
            CloudSyncRequestError { message, auth_failed, retry_after },
        ))
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn with_cloud_sync_retry_after(self, delay: std::time::Duration) -> Self {
        let auth_failed = self.cloud_sync_auth_failed();
        match self {
            Self::Io(error) => {
                Self::cloud_sync_request(error.to_string(), error.kind(), auth_failed, Some(delay))
            }
            error => error,
        }
    }

    fn cloud_sync_response(&self) -> Option<&CloudSyncRequestError> {
        match self {
            Self::Io(error) => error.get_ref()?.downcast_ref(),
            _ => None,
        }
    }

    /// 服务端拒绝当前云同步授权。
    pub fn cloud_sync_auth_failed(&self) -> bool {
        self.cloud_sync_response().is_some_and(|error| error.auth_failed)
    }

    /// 服务端给出的下次请求等待时长。
    pub fn cloud_sync_retry_after(&self) -> Option<std::time::Duration> {
        self.cloud_sync_response()?.retry_after
    }
}

/// 核心库统一返回类型。
pub type Result<T> = std::result::Result<T, CoreError>;

/// 旧剪藏隔离提示标题（与 App i18n 文案键同源）。
pub const QUARANTINE_NOTICE_TITLE: &str = "这篇旧剪藏含有无法安全解析的内容";
/// 旧剪藏隔离提示正文（与 App i18n 文案键同源）。
pub const QUARANTINE_NOTICE_BODY: &str = "为避免泄露隐私分享参数，正文已隔离，当前不展示也不导出。旧记录原件仍保留、未被改动；请重新剪藏该页面（或重新剪藏为新的剪藏）以恢复完整阅读。";


/// 旧剪藏公开内容无法安全解析时的隔离原因（派生投影，不写回本地旧记录）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuarantineReason {
    /// 解析预算耗尽，无法证明剩余内容安全。
    BudgetExhausted,
    /// 编码层数超过固定上限，无法确认最终明文。
    OpaqueEncoding,
    /// 有界清洗后仍残留可疑敏感参数结构。
    UnresolvedSensitiveStructure,
}

impl QuarantineReason {
    /// 稳定机器可读标识（清单/测试用）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BudgetExhausted => "budget_exhausted",
            Self::OpaqueEncoding => "opaque_encoding",
            Self::UnresolvedSensitiveStructure => "unresolved_sensitive_structure",
        }
    }
}

/// 批量删除（彻底删除/清空回收站）的真实结果。
///
/// 部分条目失败时不丢弃已完成项：界面按 `deleted` 精确裁剪撤销栈并刷新，
/// 同时用 `failed` 与 `error` 给出准确反馈。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeleteOutcome {
    /// 本次真正从索引与磁盘删除的条目 ID（保序）。
    pub deleted: Vec<ItemId>,
    /// 逐条处理时失败的数量（不含跳过项）。
    pub failed: usize,
    /// 首条失败原因；成功时为 `None`。
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
/// 批量移入回收站/恢复的逐项结果；部分失败仍保留已完成项。
pub struct ItemOpOutcome {
    /// 本次实际完成变迁的条目 ID（保序）。
    pub succeeded: Vec<ItemId>,
    /// 逐条处理时失败的数量。
    pub failed: usize,
    /// 首条失败原因；全部成功时为 `None`。
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
/// 图库基本信息。
pub struct LibraryInfo {
    /// 库根目录。
    pub root: PathBuf,
    /// 库 ID。
    pub id: String,
    /// 库名称。
    pub name: String,
}

#[derive(Debug, Clone, Default)]
/// 侧栏计数。
pub struct Counts {
    /// 未归档、未进回收站的条目数。
    pub all: usize,
    /// 未进回收站的收件箱条目数。
    pub inbox: usize,
    /// 未进回收站的归档条目数。
    pub archived: usize,
    /// 未归档、未进回收站的收藏数。
    pub favorite: usize,
    /// 未归档、未进回收站且不属于任何文件夹的条目数。
    pub uncategorized: usize,
    /// 未归档、未进回收站且没有任何标签的条目数。
    pub untagged: usize,
    /// 未归档、未进回收站且未读的条目数。
    pub unread: usize,
    /// 未归档、未进回收站且含划词高亮的条目数。
    pub highlighted: usize,
    /// 回收站条目数。
    pub trashed: usize,
}

/// 列表条目的来源类型（四来源统一展示与按来源过滤用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemSourceKind {
    /// 当前 Fullfold 内部图库条目。
    Internal,
    /// 本机文件夹外部只读仓库。
    Folder,
    /// Quiet 外部只读仓库。
    Quiet,
    /// Obsidian 外部只读仓库。
    Obsidian,
    /// Eagle 图库（`.library`）外部只读仓库。
    Eagle,
}

impl ItemSourceKind {
    /// 稳定短名（协议/持久化/测试共用）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::Folder => "folder",
            Self::Quiet => "quiet",
            Self::Obsidian => "obsidian",
            Self::Eagle => "eagle",
        }
    }
}

/// 外部搜索命中的来源定位信息；内部条目该字段为 `None`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalItemOrigin {
    /// 来源类型（本机文件夹 / Quiet / Obsidian）。
    pub source: ItemSourceKind,
    /// 侧栏仓库稳定 id。
    pub repo_id: String,
    /// 仓库显示名。
    pub repo_name: String,
    /// 外部标签来源标识（路径哈希）。
    pub source_id: String,
    /// 实际扫描根路径（用于定位原文件与缩略图）。
    pub root: PathBuf,
    /// 相对扫描根的路径（`/` 分隔）。
    pub rel: String,
    /// 所属文件夹展示路径（`/` 分隔，可为空）。
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq)]
/// 网格用摘要，不读整份 `item.json`。
pub struct ItemSummary {
    /// 条目 ID。
    pub id: ItemId,
    /// 标题。
    pub title: String,
    /// 条目类型。
    pub kind: ItemKind,
    /// 扩展名，小写、不带点。
    pub ext: String,
    /// 像素宽。
    pub width: u32,
    /// 像素高。
    pub height: u32,
    /// 原图字节数。
    pub bytes: u64,
    /// 添加时间，unix 毫秒。
    pub added_at: i64,
    /// 是否收藏。
    pub favorite: bool,
    /// 标签，小写去重。
    pub tags: Vec<String>,
    /// 色板，`#RRGGBB`，最多 8 个。
    pub palette: Vec<String>,
    /// 来源链接。
    pub source_url: Option<String>,
    /// 文章作者。
    pub author: Option<String>,
    /// 文章摘要。
    pub excerpt: Option<String>,
    /// 预计阅读分钟数；图片为 0。
    pub reading_min: u32,
    /// 视频时长（毫秒）；非视频条目为 0。
    pub duration_ms: u64,
    /// 视频预计文件体积（站点元数据，字节）；未知或非视频为 `None`。
    pub expected_bytes: Option<u64>,
    /// 是否已读。
    pub read: bool,
    /// 划词高亮条数。
    pub highlight_count: usize,
    /// 文章是否有本地封面图；视频为是否有本地封面帧。
    pub has_cover: bool,
    /// 视频剪藏来源平台（`x` / `weibo` / `xiaohongshu` 等）；非视频为 `None`。
    pub platform: Option<String>,
    /// 视频是否已下载可离线播放。
    pub video_ready: bool,
    /// 站点图标绝对路径；没有采集到或文件已缺失时为 `None`。
    pub site_icon: Option<PathBuf>,
    /// 外部只读来源定位；内部图库条目为 `None`。
    pub origin: Option<ExternalItemOrigin>,
    /// 图库星级评分：`0` 未评分，`1..=5` 星级（外部只读图默认 0）。
    pub rating: u8,
    /// 是否为实况照片（静态主图 + 伴生短视频同一素材）。
    pub is_live_photo: bool,
    /// 伴生视频相对条目目录的路径（如 `files/live.mov`）；非实况或缺失时为 `None`。
    pub live_photo_video: Option<String>,
}

/// 单条视频上限：一条剪藏最多携带 24 个视频（多图/多推文帖子）。
pub const MAX_ATTACHED_VIDEOS: usize = 24;
/// 视频封面 base64 原串上限（约 512 KiB 图片编码后的长度）。
pub const MAX_VIDEO_POSTER_DATA_CHARS: usize = 720 * 1024;
/// 视频封面解码后的字节上限。
pub const MAX_VIDEO_POSTER_BYTES: usize = 512 * 1024;
/// 实况照片伴生短视频字节上限（捕获载荷内联或直链下载共用）。
pub const MAX_LIVE_VIDEO_BYTES: u64 = 24 * 1024 * 1024;

/// 条目内的一条视频（多视频条目的最小单元）。
///
/// 真相源是 `item.json` 的 `videos` 数组；旧条目没有该字段时由
/// [`Item::effective_videos`] 按单槽字段自动合成 `v0`，零迁移兼容。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ItemVideo {
    /// 条目内稳定 ID：`v1`、`v2`…；旧条目自动合成 `v0`。
    pub id: String,
    /// 稳定来源身份（平台 + 规范化媒体/封面地址），用于重抓时跨顺序匹配同一视频。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_key: Option<String>,
    /// 该视频原页（X 长串可精确到子推文 status URL）。
    pub page_url: String,
    /// 可选直链（支持无后缀直链，如 GitHub user-attachments）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    /// 平台标识：`x` / `weibo` / `xiaohongshu` / `bilibili` / `generic`。
    #[serde(default)]
    pub platform: String,
    /// 视频专属本地封面（如 `files/videos/v1.jpg`），与 `item.cover` 彻底解耦。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    /// 已下载的本地视频（如 `files/videos/v1.mp4`）；旧条目为 `files/original.mp4`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// 时长（毫秒）。
    #[serde(default)]
    pub duration_ms: u64,
    /// 视频宽；未知为 0。
    #[serde(default)]
    pub width: u32,
    /// 视频高；未知为 0。
    #[serde(default)]
    pub height: u32,
    /// 已下载文件的字节数；未下载为 0。
    #[serde(default)]
    pub bytes: u64,
    /// 视频内容身份的完整 SHA-256（小写十六进制）；下载完成写入，释放本地缓存永不清空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    /// 视频内容身份的字节数；下载完成写入，释放本地缓存永不清空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_bytes: Option<u64>,
    /// 站点元数据给出的预计体积（字节）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_bytes: Option<u64>,
    /// 是否为 GIF 转视频（X 的 `tweet_video` 等）。
    #[serde(default)]
    pub is_gif: bool,
}

/// 视频 ID 合法性：1–32 个 ASCII 字母 / 数字 / `_` / `-`（用于本地路径片段）。
pub fn valid_video_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// 文章内联图片的本地文件与像素尺寸；阅读器用它预留版位，避免图片解码后跳页。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InlineImage {
    /// 相对库根的路径，例如 `files/inline/abc.webp`，与 `content.md` 引用完全一致。
    pub path: String,
    /// 像素宽。
    pub width: u32,
    /// 像素高。
    pub height: u32,
}

/// 正文配图能否加入图库，以及当前是否已存在同一张原图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArticleImageState {
    /// 本地真实配图可用，尚未加入图库。
    Available,
    /// 图库已有同一原图（未删除），且当前库当前文章的出处已经记录。
    InGallery {
        /// 已有图库条目的 ID。
        id: ItemId,
    },
    /// 图库已有同一原图（未删除），但当前库当前文章的出处尚未记录
    /// （例如恢复成功后的补出处写入失败）；需用户显式补记，浏览查询只读不写库。
    InGalleryUnlinked {
        /// 已有图库条目的 ID。
        id: ItemId,
    },
    /// 图库已有同一原图，但条目在回收站中（不会自动恢复）。
    InTrash {
        /// 回收站中的图库条目 ID。
        id: ItemId,
    },
    /// 不可用；`reason` 是可直接展示给用户的原因。
    Unusable {
        /// 不可用原因。
        reason: String,
    },
}

/// 单张正文配图的状态探测结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArticleImageStatus {
    /// 正文里的图片目标（相对文章条目的路径，例如 `files/inline/ab12cd34.jpg`）。
    pub dest: String,
    /// 当前状态。
    pub state: ArticleImageState,
}

/// 正文配图加入图库的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdoptImageOutcome {
    /// 已新建图库图片条目：同库硬链接复用原件（必要时另链派生预览），进入收件箱。
    Added {
        /// 新图库条目 ID。
        id: ItemId,
    },
    /// 图库已有同一原图：未新建条目，界面直接定位到已有条目。
    AlreadyInGallery {
        /// 已有图库条目 ID。
        id: ItemId,
    },
    /// 同一原图在回收站：未新建、未自动恢复，需用户确认后恢复。
    InTrash {
        /// 回收站中的图库条目 ID。
        id: ItemId,
    },
    /// 当前文件系统或目录不支持硬链接共用原件；未写入任何条目或文件。
    LinkUnsupported {
        /// 可直接展示给用户的说明。
        reason: String,
    },
}

/// 图库图片的一条出处：来自哪篇剪藏的哪张正文配图。
///
/// 只保存定位键（资料库 / 文章 / 文章内相对目标），标题、作者、站点、位置
/// 都在读取时按当前文章内容实时解析，避免正文改动后留下过期快照。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct ItemSourceRef {
    /// 建立关联时的资料库 ID；换库或复制到其它库后自动失效。
    #[serde(default)]
    pub library_id: String,
    /// 来源剪藏文章条目 ID。
    pub article_id: ItemId,
    /// 文章条目内相对配图目标（例如 `files/inline/ab12cd34.jpg`）。
    pub dest: String,
}

/// 图库评分筛选条件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RatingFilter {
    /// 只看未评分的图库素材（`rating == 0`）。
    Unrated,
    /// 只看评分不低于 N 星的素材（N 取 1..=5）。
    AtLeast(u8),
}

/// 图库图片出处解析结果：只返回当前资料库中仍未删除、且正文仍引用该配图的文章。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedItemSource {
    /// 来源剪藏文章条目 ID。
    pub article_id: ItemId,
    /// 正文配图相对目标。
    pub dest: String,
    /// 文章标题。
    pub article_title: String,
    /// 文章作者。
    pub author: Option<String>,
    /// 文章来源链接。
    pub source_url: Option<String>,
    /// 文章添加时间，unix 毫秒。
    pub added_at: i64,
    /// 文章发布时间，原样保存。
    pub published_at: Option<String>,
    /// 该图在正文中的序号（从 1 开始）。
    pub index: u32,
    /// 正文当前共有多少张本地配图。
    pub total: u32,
    /// 本地配图绝对路径；文件缺失时为 `None`。
    pub file_path: Option<PathBuf>,
}

/// 剪藏正文配图目录中的一条派生记录（只读浏览，不写入图库）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipImageEntry {
    /// 所属剪藏文章条目 ID。
    pub article_id: ItemId,
    /// 文章标题。
    pub article_title: String,
    /// 文章作者。
    pub author: Option<String>,
    /// 文章来源链接。
    pub source_url: Option<String>,
    /// 文章添加时间，unix 毫秒。
    pub added_at: i64,
    /// 文章发布时间，原样保存。
    pub published_at: Option<String>,
    /// 正文配图相对目标。
    pub dest: String,
    /// 该图在正文中的序号（从 1 开始）。
    pub index: u32,
    /// 正文当前共有多少张本地配图。
    pub total: u32,
    /// 图片像素宽；旧条目没记录时为 0。
    pub width: u32,
    /// 图片像素高；旧条目没记录时为 0。
    pub height: u32,
    /// 本地配图绝对路径；缺失或越界时为 `None`。
    pub file_path: Option<PathBuf>,
    /// 不可用原因（缺失 / 越界 / 无法确认原图等）；可用时为 `None`。
    pub unavailable: Option<String>,
    /// 可靠持久化出处确认的图库条目 ID（含回收站中的条目）。
    ///
    /// 旧版条目若只有来源网址 + 原始文件名吻合、没有持久化出处且未校验内容，
    /// 这里保持 `None`，并在 `gallery_unconfirmed` 标记「未确认」。
    pub gallery_id: Option<ItemId>,
    /// 已入库图库条目是否在回收站中。
    pub gallery_trashed: bool,
    /// 仅凭旧元数据可能存在同图图库条目，但缺少可靠出处且未校验原件内容：
    /// 不得当作已入库，不提供跳转，也不计入「已入库」数量。
    pub gallery_unconfirmed: bool,
}

/// 全部剪藏正文配图的派生目录。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipImageCatalog {
    /// 按文章添加时间倒序、正文顺序排列的正文配图。
    pub entries: Vec<ClipImageEntry>,
    /// 读取失败而跳过的文章数。
    pub unreadable_articles: usize,
}

/// 剪藏正文配图目录的一页派生结果（只读浏览，不写图库）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipImagePage {
    /// 本页条目，顺序为文章添加时间倒序、正文顺序。
    pub entries: Vec<ClipImageEntry>,
    /// 派生索引中当前可用的条目总数。
    pub total: usize,
    /// 下一页偏移；当前已是最后一页时为 `None`。
    pub next_offset: Option<usize>,
    /// 尚未写入派生索引的活跃文章数（由有界后台增量加载补齐）。
    pub pending_articles: usize,
    /// 读取失败而标记为不可读的文章数。
    pub unreadable_articles: usize,
}

/// 剪藏配图目录后台增量加载的一步结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipImageBackfill {
    /// 本步读取的文章数。
    pub processed_articles: usize,
    /// 本步写入派生索引的配图条目数。
    pub added_entries: usize,
    /// 仍未写入派生索引的活跃文章数。
    pub pending_articles: usize,
    /// 读取失败而标记为不可读的文章数。
    pub unreadable_articles: usize,
}

/// 批量把正文配图加入图库的单项结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoptBatchItem {
    /// 来源文章条目 ID。
    pub article_id: ItemId,
    /// 来源正文配图目标。
    pub dest: String,
    /// 加入结果；单项失败不影响其它项。
    pub outcome: std::result::Result<AdoptImageOutcome, String>,
}

/// 批量把正文配图加入图库的汇总结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdoptBatchResult {
    /// 按请求顺序排列的逐项结果。
    pub items: Vec<AdoptBatchItem>,
}

/// 一次评分写入的逐项结果；失败项尽量附带回读到的当前真实条目。
#[derive(Debug, Clone)]
pub struct RatingPatchOutcome {
    /// 请求写入的条目 ID。
    pub id: ItemId,
    /// 写入成功时的条目；失败时为回读到的当前真实条目（回读也失败则为 `None`）。
    pub item: Option<Item>,
    /// 保存失败原因；成功时为 `None`。
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
/// 单条素材的完整信息。
pub struct Item {
    /// 条目 ID。
    pub id: ItemId,
    /// 标题。
    pub title: String,
    /// 备注。
    pub note: String,
    /// 标签，小写去重。
    pub tags: Vec<String>,
    /// 所属文件夹 ID。
    pub folders: Vec<FolderId>,
    /// 是否收藏。
    pub favorite: bool,
    /// 条目类型。
    pub kind: ItemKind,
    /// 条目状态。
    pub status: ItemStatus,
    /// 添加时间，unix 毫秒。
    pub added_at: i64,
    /// 原始文件名。
    pub original_filename: String,
    /// 扩展名，小写、不带点。
    pub ext: String,
    /// 原图字节数。
    pub bytes: u64,
    /// 像素宽。
    pub width: u32,
    /// 像素高。
    pub height: u32,
    /// 原图内容的 SHA-256，小写十六进制。
    pub sha256: String,
    /// 色板，`#RRGGBB`，最多 8 个。
    pub palette: Vec<String>,
    /// 导入来源路径，仅记录，不做引用。
    pub source_path: Option<String>,
    /// 导入来源链接（公开/展示/导出均使用此字段，已剥离追踪与分享令牌）。
    pub source_url: Option<String>,
    /// 仅本机私有打开链接（如小红书分享笔记需保留最小 `xsec_token`）；
    /// 只用于桌面端「打开来源」，不进入展示、复制、导出、快照与索引。
    pub source_open_url: Option<String>,
    /// 文章作者。
    pub author: Option<String>,
    /// 文章发布时间，原样保存。
    pub published_at: Option<String>,
    /// 文章摘要。
    pub excerpt: Option<String>,
    /// 预计阅读分钟数；图片为 0。
    pub reading_min: u32,
    /// 视频时长（毫秒）；非视频条目为 0。
    pub duration_ms: u64,
    /// 视频预计文件体积（站点元数据，字节）；未知或非视频为 `None`。
    pub expected_bytes: Option<u64>,
    /// 视频剪藏来源平台（`x` / `weibo` / `xiaohongshu` 等）；非视频为 `None`。
    pub platform: Option<String>,
    /// 旧单槽播放文件相对路径（如 `files/original.mp4`）；新条目以下方 `videos` 为准。
    pub video_file: Option<String>,
    /// 条目内全部视频；旧条目为空，用 [`Item::effective_videos`] 取兼容视图。
    pub videos: Vec<ItemVideo>,
    /// 文章封面相对路径，例如 `files/cover.jpg`；视频为封面帧。
    pub cover: Option<String>,
    /// 文章内联图片的本地路径与像素尺寸，供阅读器预留版位。
    pub inline_images: Vec<InlineImage>,
    /// 正文图片宽度比例（%）：键为正文图片目标（与 `inline_images.path` 一致），
    /// 值为 25–100；缺省空表表示全部 100% 适配宽度。
    pub image_widths: std::collections::BTreeMap<String, u8>,
    /// 站点图标相对路径，例如 `files/site-icon.png`；旧条目或采集失败为 `None`。
    pub site_icon: Option<String>,
    /// 作者头像相对路径，例如 `files/avatar.png`；旧条目或采集失败为 `None`。
    pub author_avatar: Option<String>,
    /// 派生显示图相对路径，例如 `files/render.png`；SVG/TIFF/BMP/ICO 入库时生成。
    /// 展示链路优先使用它，原文件仍是数据真相源。
    pub render: Option<String>,
    /// 是否已读。
    pub read: bool,
    /// 阅读进度（0.0–1.0）。
    pub read_progress: f32,
    /// 划词高亮与批注列表。
    pub highlights: Vec<Highlight>,
    /// 图片上的自由标注（相对原图的归一化坐标）。
    pub image_notes: Vec<ImageNote>,
    /// 视频时间线笔记（按视频与时间点定位）。
    pub video_notes: Vec<VideoNote>,
    /// 下载失败未本地化的远程图片 URL 列表。
    pub failed_images: Vec<String>,
    /// 用户已手动关闭「外链图片未本地化」提示；关闭后阅读器不再重新累计该提示。
    pub failed_images_dismissed: bool,
    /// 进回收站的时间，unix 毫秒；未删除为 `None`。
    pub deleted_at: Option<i64>,
    /// 与本地 Quiet 文档的关联；未关联为 `None`。
    pub quiet_doc: Option<QuietDoc>,
    /// 图库素材星级（0 表示未评分，1..=5 表示一星到五星）；旧条目缺省为 0。
    pub rating: u8,
    /// 正文配图出处列表（一图可多出处）；旧条目缺省为空。
    pub sources: Vec<ItemSourceRef>,
    /// 可选网页剪藏模板（购物 / 选型 / 表格）；证据不足或旧条目为 `None`。
    pub template: Option<ClipTemplate>,
    /// AI 对话结构化归档（轮次/块/图片 Prompt）；普通条目或旧条目为 `None`。
    pub chat: Option<crate::chat::ChatArchive>,
    /// 是否为实况照片（静态主图 + 伴生短视频同一素材）；旧条目缺省为 false。
    pub is_live_photo: bool,
    /// 伴生视频相对条目目录的路径（如 `files/live.mov`）；非实况或缺失时为 `None`。
    pub live_photo_video: Option<String>,
}

impl Item {
    /// 打开原网页使用的地址：优先本机私有打开链接（仅用于跳转），
    /// 展示/复制/导出仍只读取已清洗的 `source_url`。
    pub fn open_source_url(&self) -> Option<&str> {
        self.source_open_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .or_else(|| {
                self.source_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
            })
    }

    /// 统一视频视图：新条目直接返回 `videos`；旧单槽条目自动合成 `v0`。
    pub fn effective_videos(&self) -> Vec<ItemVideo> {
        if !self.videos.is_empty() {
            return self.videos.clone();
        }
        if self.kind != ItemKind::Video && self.platform.is_none() && self.video_file.is_none() {
            return Vec::new();
        }
        // 旧无 videos[] 单槽视频以条目级 sha256 / bytes 作为内容身份。
        let (legacy_sha, legacy_bytes) = if self.kind == ItemKind::Video {
            let sha = self.sha256.trim();
            (
                (!sha.is_empty()).then(|| sha.to_string()),
                (self.bytes > 0).then_some(self.bytes),
            )
        } else {
            (None, None)
        };
        vec![ItemVideo {
            id: "v0".to_string(),
            source_key: None,
            page_url: self.source_url.clone().unwrap_or_default(),
            media_url: None,
            platform: self.platform.clone().unwrap_or_default(),
            poster: self.cover.clone(),
            file: self.video_file.clone(),
            duration_ms: self.duration_ms,
            width: self.width,
            height: self.height,
            bytes: self.bytes,
            content_sha256: legacy_sha,
            content_bytes: legacy_bytes,
            expected_bytes: self.expected_bytes,
            is_gif: false,
        }]
    }
}

#[derive(Debug, Clone, Default)]
/// EXIF 摘要；读不到时各字段为 `None`，不报错。
pub struct Exif {
    /// 相机。
    pub camera: Option<String>,
    /// 镜头。
    pub lens: Option<String>,
    /// 拍摄时间，`"2026-10-07 15:55"`。
    pub taken_at: Option<String>,
    /// ISO。
    pub iso: Option<u32>,
    /// 光圈，`"f/2.8"`。
    pub aperture: Option<String>,
    /// 快门，`"1/250 s"`。
    pub shutter: Option<String>,
    /// 焦距，`"35 mm"`。
    pub focal: Option<String>,
}

#[derive(Debug, Clone)]
/// 文件夹；列表为扁平结构，父子靠 `parent` 字段。
pub struct Folder {
    /// 文件夹 ID。
    pub id: FolderId,
    /// 名称。
    pub name: String,
    /// 父文件夹 ID。
    pub parent: Option<FolderId>,
    /// 自定义图标颜色 `#RRGGBB`；`None` 表示默认石板灰。
    pub color: Option<String>,
    /// 自定义线性图标或 Emoji；`None` 表示默认文件夹图标。
    pub icon: Option<crate::icon_style::IconSpec>,
    /// 含子文件夹、排除归档与回收站的条目数。
    pub item_count: usize,
}

#[derive(Debug, Clone)]
/// 标签及使用次数。
pub struct TagCount {
    /// 标签名，小写。
    pub name: String,
    /// 使用该标签、排除归档与回收站的条目数。
    pub count: usize,
    /// 自定义线性图标或 Emoji；`None` 表示默认 `#` 标签图标。
    pub icon: Option<crate::icon_style::IconSpec>,
    /// 自定义图标颜色 `#RRGGBB`；`None` 表示默认中性灰。
    pub color: Option<String>,
}

/// 图库图片方向筛选条件（基于真实 `width` / `height`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrientationFilter {
    /// 横图（`width > height`）。
    Landscape,
    /// 竖图（`height > width`）。
    Portrait,
}

#[derive(Debug, Clone, Default)]
/// 查询筛选条件。
pub struct Filter {
    /// 标题、备注、标签、原文件名、来源链接的全文搜索。
    pub text: String,
    /// 只看收藏。
    pub favorite: bool,
    /// 只看收件箱（默认视图内再限定）。
    pub inbox: bool,
    /// 只看归档；优先于 `inbox`，仍低于 `trashed`。
    pub archived: bool,
    /// 不属于任何文件夹。
    pub uncategorized: bool,
    /// 没有任何标签。
    pub untagged: bool,
    /// 同时满足（AND）的标签。
    pub tags: Vec<String>,
    /// 文件夹，含子文件夹。
    pub folders: Vec<FolderId>,
    /// `#RRGGBB`，在感知均匀色空间按色系（有彩色）或明度（白 / 灰 / 黑）匹配。与色板中任一主色命中即返回。
    pub colors: Vec<String>,
    /// 小写、不带点的扩展名。
    pub exts: Vec<String>,
    /// 空间范围过滤（图库 vs 网页剪藏）；`None` 表示全部。
    pub scope: Option<ScopeFilter>,
    /// 按内容类型过滤（图片 / 文章）；`None` 表示全部。
    pub kind: Option<ItemKind>,
    /// 只看未读。
    pub unread: bool,
    /// 只看含划词高亮的条目。
    pub has_highlights: bool,
    /// 按图片方向过滤（横图 / 竖图）；`None` 表示全部。
    pub orientation: Option<OrientationFilter>,
    /// `true` 只看回收站。
    pub trashed: bool,
    /// 图库星级筛选；`None` 表示不限制。
    pub rating: Option<RatingFilter>,
}

/// 排序方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// 添加时间倒序。
    AddedDesc,
    /// 添加时间正序。
    AddedAsc,
    /// 标题正序。
    TitleAsc,
    /// 标题倒序。
    TitleDesc,
    /// 文件大小倒序。
    SizeDesc,
    /// 文件大小正序。
    SizeAsc,
}

impl Sort {
    /// 稳定的持久化名称（与 `fullfold-cli --sort` 共用同一套字符串）。
    pub fn as_str(self) -> &'static str {
        match self {
            Sort::AddedDesc => "added-desc",
            Sort::AddedAsc => "added-asc",
            Sort::TitleAsc => "title-asc",
            Sort::TitleDesc => "title-desc",
            Sort::SizeDesc => "size-desc",
            Sort::SizeAsc => "size-asc",
        }
    }

    /// 从持久化名称解析；未知值返回 `None`，由调用方回退默认。
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "added-desc" => Some(Sort::AddedDesc),
            "added-asc" => Some(Sort::AddedAsc),
            "title-asc" => Some(Sort::TitleAsc),
            "title-desc" => Some(Sort::TitleDesc),
            "size-desc" => Some(Sort::SizeDesc),
            "size-asc" => Some(Sort::SizeAsc),
            _ => None,
        }
    }
}

#[cfg(test)]
mod sort_tests {
    use super::Sort;

    #[test]
    fn sort_names_roundtrip() {
        for sort in [
            Sort::AddedDesc,
            Sort::AddedAsc,
            Sort::TitleAsc,
            Sort::TitleDesc,
            Sort::SizeDesc,
            Sort::SizeAsc,
        ] {
            assert_eq!(Sort::from_str(sort.as_str()), Some(sort));
        }
    }

    #[test]
    fn sort_rejects_unknown_names() {
        assert_eq!(Sort::from_str(""), None);
        assert_eq!(Sort::from_str("最近添加"), None);
        assert_eq!(Sort::from_str("AddedDesc"), None);
    }
}

#[derive(Debug, Clone)]
/// 一页查询结果。
pub struct Page {
    /// 本页条目。
    pub items: Vec<ItemSummary>,
    /// 满足条件的总数，不等同本页数量。
    pub total: usize,
}

/// 全局搜索面板的一条正文命中。
#[derive(Debug, Clone)]
pub struct BodyHit {
    /// 条目 ID。
    pub id: ItemId,
    /// 标题。
    pub title: String,
    /// 正文摘要片段；命中的词用 `\u{1}` 与 `\u{2}` 包裹，供界面高亮。
    pub snippet: String,
}

/// 全局搜索面板的一条批注命中：真实划词高亮/批注记录文本及其所属条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationHit {
    /// 所属条目 ID。
    pub item_id: ItemId,
    /// 所属条目标题。
    pub item_title: String,
    /// 所属条目类型。
    pub item_kind: ItemKind,
    /// 高亮记录 ID（条目内唯一）。
    pub highlight_id: String,
    /// 划词引文原文。
    pub quote: String,
    /// 批注文字（可为空）。
    pub note: String,
    /// 高亮颜色键。
    pub color: String,
    /// 批注创建时间（unix 毫秒；旧记录可能为 0）。
    pub created_at: i64,
    /// 所属条目添加时间（unix 毫秒）。
    pub added_at: i64,
}

/// 全局搜索面板的一条文件夹命中：真实文件夹名、路径与条目数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderHit {
    /// 文件夹 ID。
    pub id: FolderId,
    /// 文件夹名。
    pub name: String,
    /// 祖先路径（`父 / 子`）；顶层文件夹为空。
    pub path: String,
    /// 含子文件夹的条目数。
    pub item_count: usize,
    /// 所属空间（图库 / 剪藏），用于打开对应文件夹视图。
    pub scope: ScopeFilter,
}

#[derive(Debug, Clone, Default)]
/// 全局搜索面板的分组结果。
pub struct SearchGroups {
    /// 标题与元数据命中的条目，按时间倒序。
    pub title_hits: Vec<ItemSummary>,
    /// 标题命中总数，可能大于返回条数。
    pub title_total: usize,
    /// 仅在正文命中的条目，按相关度排序；正文索引未就绪时为空。
    pub body_hits: Vec<BodyHit>,
    /// 正文命中总数，可能大于返回条数。
    pub body_total: usize,
    /// 命中划词高亮引文或批注文字的记录，按条目时间与批注时间倒序。
    pub annotation_hits: Vec<AnnotationHit>,
    /// 批注命中总数，可能大于返回条数。
    pub annotation_total: usize,
    /// 名称或祖先路径命中查询词的文件夹，按名称排序。
    pub folder_hits: Vec<FolderHit>,
    /// 文件夹命中总数，可能大于返回条数。
    pub folder_total: usize,
}

/// 导入来源。
pub enum ImportSource {
    /// 本机文件或文件夹；文件夹递归导入。
    Paths(Vec<PathBuf>),
    /// 内存中的图片字节与文件名。
    Bytes {
        /// 图片内容。
        bytes: Vec<u8>,
        /// 文件名，用于推断格式与默认标题。
        filename: String,
    },
    /// 外部仓库图片按原件导入，并携带当时已核对的 Fullfold 标签：
    /// 首次入库带标签；命中同内容重复条目时只补缺少的标签，不覆盖已有标签，之后互不联动。
    TaggedPath {
        /// 本机图片文件路径。
        path: PathBuf,
        /// 导入时从外部记录核对得到的标签（归一化在核心执行）。
        tags: Vec<String>,
    },
    /// 本地视频文件（Apple 照片 / 外部文件夹 / 拖入的视频）：复制原件并生成可播放视频条目。
    LocalVideo {
        /// 本地视频文件路径。
        path: PathBuf,
        /// 原始文件名（含扩展名，用于标题与扩展名推断）。
        filename: String,
        /// 封面帧临时文件（JPEG/PNG）；没有时卡片显示占位图标。
        poster: Option<PathBuf>,
        /// 视频时长（毫秒）。
        duration_ms: u64,
        /// 视频宽。
        width: u32,
        /// 视频高。
        height: u32,
    },
    /// 为内部导入源附加显式 `source_path`（与原件原子落盘，避免先写临时路径再补丁）。
    /// 若命中同 SHA-256 的活跃重复条目：空来源安全补齐，同来源静默跳过，非空异来源明确报错不覆盖。
    WithSourcePath {
        /// 原始导入源。
        inner: Box<ImportSource>,
        /// 显式来源标识（例如 `apple-photo://<localIdentifier>`）。
        source_path: String,
    },
    /// 为图片导入源附加伴生短视频：核心把静态主图与伴生视频存成一条实况照片素材
    /// （`is_live_photo = true` + `live_photo_video`）。伴生视频缺失时按普通图片导入。
    WithLiveVideo {
        /// 原始图片导入源（必须产生图片条目）。
        inner: Box<ImportSource>,
        /// 伴生视频本地路径（临时文件，导入时复制进条目目录）。
        video_path: PathBuf,
        /// 伴生视频原始文件名（用于推断扩展名）。
        video_filename: String,
    },
}

impl ImportSource {
    /// 为当前导入源绑定显式 `source_path`。
    pub fn with_source_path(self, source_path: impl Into<String>) -> Self {
        Self::WithSourcePath {
            inner: Box::new(self),
            source_path: source_path.into(),
        }
    }

    /// 为当前图片导入源绑定伴生短视频（实况照片）。
    pub fn with_live_video(
        self,
        video_path: impl Into<PathBuf>,
        video_filename: impl Into<String>,
    ) -> Self {
        Self::WithLiveVideo {
            inner: Box::new(self),
            video_path: video_path.into(),
            video_filename: video_filename.into(),
        }
    }
}

/// 捕获来源页面信息。
#[derive(Debug, Clone, Default)]
pub struct CaptureSource {
    /// 页面 URL。
    pub url: String,
    /// 页面标题。
    pub title: String,
    /// 站点名或域名。
    pub site: String,
    /// 作者。
    pub author: Option<String>,
    /// 发布时间，原样字符串。
    pub published_at: Option<String>,
    /// 摘要。
    pub excerpt: Option<String>,
    /// 仅本机私有打开链接（如小红书分享笔记需保留最小 xsec_token）；
    /// 不进入公开来源、索引、导出、快照与日志。
    pub private_url: Option<String>,
}

/// 待下载的一张图片。
#[derive(Debug, Clone, Default)]
pub struct CaptureImage {
    /// 图片 URL。
    pub url: String,
    /// alt 文本。
    pub alt: String,
    /// 图注。
    pub caption: String,
    /// 声明宽度，未知为 0。
    pub width: u32,
    /// 声明高度，未知为 0。
    pub height: u32,
    /// `cover`、`inline` 或 `snapshot`（仅快照样式背景图；下载失败不计入正文缺图提示）。
    pub role: String,
    /// 可选：浏览器扩展已抓取的图片字节（Base64 或 data URL），存在时跳过桌面端公网下载。
    pub data_base64: Option<String>,
    /// 可选：扩展单独生成的预览图字节（Base64 或 data URL）。AVIF/HEIC 等核心不能直接
    /// 解码的现代原图由浏览器转码预览；`data_base64` 仍保留原图字节，绝不互相覆盖。
    pub preview_data_base64: Option<String>,
    /// 可选：同一张图在页面上的其他候选规格 URL（按优先顺序），仅用于正文/快照本地映射，
    /// 不会触发额外下载。旧载荷缺省为空。
    pub fallback_urls: Vec<String>,
    /// 可选：单图级作者（如 Unsplash 合集里的摄影师），为空时回退来源作者。
    pub author: Option<String>,
    /// 可选：单图级原页链接（如该照片详情页），为空时回退来源链接。
    pub source_url: Option<String>,
    /// 可选：单图级发布日期（如 Unsplash 列表各作品自己的 published_at）。
    pub published_at: Option<String>,
    /// 可选：来源页面里读到的拍摄参数（如 Unsplash 照片页）；
    /// 原图文件没有 EXIF 时用它兜底展示。
    pub exif: Option<Exif>,
    /// 可选：实况照片伴生短视频直链（与当前图片配成一条实况素材）。
    pub live_video_url: Option<String>,
    /// 可选：扩展在浏览器上下文抓到的伴生短视频字节（Base64 或 data URL）。
    pub live_video_data_base64: Option<String>,
}

/// 扩展提取出的文章正文。
#[derive(Debug, Clone, Default)]
pub struct CaptureArticle {
    /// Markdown 正文。
    pub markdown: String,
    /// 原始 HTML，核心库会重新清洗。
    pub html: String,
    /// 纯文本。
    pub text: String,
    /// 预计阅读分钟数。
    pub reading_min: u32,
    /// 可选网页剪藏模板；缺省时按普通正文与快照展示。
    pub template: Option<ClipTemplate>,
    /// 可选 AI 对话结构化归档（轮次/块/图片 Prompt）；普通文章缺省。
    pub chat: Option<crate::chat::ChatArchive>,
    /// PNG bytes for independent quote author avatar slots. Empty entries use a placeholder.
    pub quote_avatars: Vec<Option<String>>,
    /// Abort before committing if any cover or inline image cannot be saved.
    pub require_all_images: bool,
}

/// 捕获类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureKind {
    /// 一组图片。
    #[default]
    Images,
    /// 一整篇文章。
    Article,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
/// 网页中随文章保存的视频元数据，不包含视频文件。
pub struct AttachedVideoPayload {
    /// 条目内稳定 ID（`v1`、`v2`…）；旧载荷缺省，由捕获侧补齐。
    #[serde(default)]
    pub id: Option<String>,
    /// 稳定来源身份（平台 + 规范化媒体/封面地址）；重抓按它而非出场顺序继承文件与笔记。
    #[serde(default)]
    pub source_key: Option<String>,
    /// 视频所在网页（X 长串可精确到子推文 status URL）。
    pub page_url: String,
    /// 页面中可直接访问的视频地址（允许无后缀直链）。
    #[serde(default)]
    pub media_url: Option<String>,
    /// 视频封面地址。
    #[serde(default)]
    pub poster: Option<String>,
    /// 浏览器 canvas 截帧：`data:image/...;base64,...` 或裸 base64（单张解码上限 512 KiB）。
    #[serde(default)]
    pub poster_data_base64: Option<String>,
    /// 来源平台。
    #[serde(default)]
    pub platform: Option<String>,
    /// 时长（毫秒）。
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// 视频宽。
    #[serde(default)]
    pub width: Option<u32>,
    /// 视频高。
    #[serde(default)]
    pub height: Option<u32>,
    /// 预估视频字节数。
    #[serde(default)]
    pub expected_bytes: Option<u64>,
    /// 是否为 GIF 转视频。
    #[serde(default)]
    pub is_gif: bool,
}

impl AttachedVideoPayload {
    /// 该载荷在条目内的视频 ID：显式给出且合法时用它，否则按序号补 `v1`、`v2`…
    pub fn normalized_id(&self, index: usize) -> String {
        self.id
            .as_deref()
            .map(str::trim)
            .filter(|id| valid_video_id(id))
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("v{}", index + 1))
    }
}

#[derive(Debug, Clone, Default)]
/// 浏览器捕获载荷，字段与本地桥 JSON 一致。
pub struct CapturePayload {
    /// 捕获类型。
    pub kind: CaptureKind,
    /// 来源页面信息。
    pub source: CaptureSource,
    /// 图片列表。
    pub images: Vec<CaptureImage>,
    /// 文章正文；图片捕获时为 `None`。
    pub article: Option<CaptureArticle>,
    /// 文章附带的视频信息；旧载荷默认为无。
    pub video: Option<AttachedVideoPayload>,
    /// 多视频载荷（新首选）；非空时以它为准，旧单槽 `video` 仅在为空时兜底。
    pub videos: Vec<AttachedVideoPayload>,
    /// 可选：剪藏时顺手打上的标签。
    pub tags: Vec<String>,
    /// 可选：剪藏时顺手归入的文件夹 ID。
    pub folders: Vec<FolderId>,
    /// 可选：剪藏时顺手写的备注。
    pub note: String,
    /// 可选：扩展压缩好的站点图标（64×64 PNG data URL 或裸 Base64），仅文章捕获使用。
    pub site_icon: Option<String>,
    /// 可选：扩展压缩好的作者头像（96×96 PNG data URL 或裸 Base64），仅文章捕获使用。
    pub author_avatar: Option<String>,
    /// 强制重抓：命中重复时仍按本次载荷补齐缺失图片/快照，并更新分类标签。
    pub refresh: bool,
}

/// 给一批视频载荷分配稳定 ID。
///
/// 显式且合法的 ID 优先、重复的显式 ID 只保留首个；缺省 ID 从 `v1` 起补，
/// 并跳过已被显式占用的编号（避免 `[{id:"v2"},{id:null}]` 撞重后把第二条丢掉）。
pub fn normalize_attached_videos(
    payloads: Vec<AttachedVideoPayload>,
) -> Vec<AttachedVideoPayload> {
    let mut taken: Vec<String> = Vec::new();
    let mut out: Vec<AttachedVideoPayload> = Vec::new();
    for mut payload in payloads {
        let explicit = payload
            .id
            .as_deref()
            .map(str::trim)
            .filter(|id| valid_video_id(id))
            .map(ToOwned::to_owned);
        match explicit {
            Some(id) if !taken.contains(&id) => {
                taken.push(id.clone());
                payload.id = Some(id);
                out.push(payload);
            }
            Some(_) => continue,
            None => {
                payload.id = None;
                out.push(payload);
            }
        }
    }
    let mut next = 1usize;
    for payload in &mut out {
        if payload.id.is_some() {
            continue;
        }
        while taken.contains(&format!("v{next}")) {
            next += 1;
        }
        let id = format!("v{next}");
        taken.push(id.clone());
        payload.id = Some(id);
        next += 1;
    }
    out
}

impl CapturePayload {
    /// 归一化后的视频清单：`videos` 优先，空时把旧单槽 `video` 当作 `v1`。
    ///
    /// ID 去重（保留首个）、上限 [`MAX_ATTACHED_VIDEOS`]、缺失 ID 跳过已占用编号。
    pub fn effective_videos(&self) -> Vec<AttachedVideoPayload> {
        let source: Vec<AttachedVideoPayload> = if self.videos.is_empty() {
            self.video.iter().cloned().collect()
        } else {
            self.videos.clone()
        };
        let mut out = normalize_attached_videos(source);
        out.truncate(MAX_ATTACHED_VIDEOS);
        out
    }
}

/// 捕获结果。
#[derive(Debug, Clone, Default)]
pub struct CaptureReport {
    /// 新增条目数。
    pub accepted: usize,
    /// 重复条目数。
    pub duplicates: usize,
    /// 下载失败项：`(URL, 原因)`。
    pub failed: Vec<(String, String)>,
    /// 新增条目 ID。
    pub items: Vec<ItemId>,
    /// 命中重复但未应用本次所选标签/文件夹/备注的条目数（如重复项在回收站）。
    pub duplicate_skipped: usize,
    /// 已保存但需要明确告知用户的情况（如来源不可确认而留空、字段未能合并）。
    pub warnings: Vec<String>,
}

/// 文章文档路径与纯文本。
#[derive(Debug, Clone)]
pub struct ArticleDoc {
    /// `files/content.md` 绝对路径。
    pub markdown_path: PathBuf,
    /// `files/snapshot.html` 绝对路径；来源没有正文 HTML（提取失败或旧版扩展）时为 `None`。
    pub html_path: Option<PathBuf>,
    /// 从 Markdown 提取的纯文本；隔离时仅含安全提示文本。
    pub text: String,
    /// 旧剪藏公开内容无法安全解析时的隔离原因；安全时为 `None`。
    pub quarantine: Option<QuarantineReason>,
}

/// 阅读器一次读取所需的公开投影文章内容（正文只读/只投影一次）。
#[derive(Debug, Clone)]
pub struct ArticleReading {
    /// 公开投影后的 Markdown；隔离时为 `None`，由界面显示重新剪藏提示。
    pub markdown: Option<String>,
    /// 已通过公开投影校验的 `files/snapshot.html` 绝对路径；无快照或隔离时为 `None`。
    pub snapshot: Option<PathBuf>,
    /// 是否存在待按需校验的 `files/snapshot.html`（未校验前不暴露路径或原文）。
    pub snapshot_available: bool,
    /// 旧剪藏公开内容无法安全解析时的隔离原因；安全时为 `None`。
    pub quarantine: Option<QuarantineReason>,
}

/// 按需校验后的文章快照公开结果。
#[derive(Debug, Clone)]
pub struct ArticleSnapshot {
    /// 已通过公开投影校验的 `files/snapshot.html` 绝对路径；无快照或隔离时为 `None`。
    pub snapshot: Option<PathBuf>,
    /// 快照公开内容无法安全解析时的隔离原因；安全时为 `None`。
    pub quarantine: Option<QuarantineReason>,
}

/// Quiet 导出结果；XML 为 DocxXML 片段。
#[derive(Debug, Clone)]
pub struct QuietExport {
    /// DocxXML 字符串。
    pub xml: String,
    /// 旧剪藏公开内容被隔离时的原因（xml 仅为安全提示片段）。
    pub quarantine: Option<QuarantineReason>,
    /// 需要复制到 Quiet 库 `.assets/` 的本地文件。
    pub assets: Vec<PathBuf>,
    /// 与 `assets` 一一对应的 XML 文件名。
    pub asset_names: Vec<String>,
    /// 未能在正文原位落色的划词下标（跨代码块等边界），供导出层兜底。
    pub unplaced: Vec<usize>,
    /// 正文块及其源码范围，供导出层把批注精确挂到对应 Quiet 块。
    pub blocks: Vec<crate::QuietXmlBlock>,
}

/// DocxXML 中一个可被 Quiet `blocks` 识别的正文块（用于批注定位）。
#[derive(Debug, Clone)]
pub struct QuietXmlBlock {
    /// 块内纯文本（不含标签），与 `quiet blocks --json` 的 text 对齐。
    pub text: String,
    /// 块在 Markdown 源码中的起始字节。
    pub start: usize,
    /// 块在 Markdown 源码中的结束字节。
    pub end: usize,
    /// 是否允许挂原生批注（标题/表格/代码块不挂）。
    pub commentable: bool,
    /// 块在 Markdown 源码中的原始切片（用于计算 quote 在块内的第几次出现）。
    pub source_text: String,
}

/// 面向 `quiet` CLI 导入的 Markdown 打包结果（支持文章与图片）。
#[derive(Debug, Clone)]
pub struct QuietMarkdownExport {
    /// 建议文档标题。
    pub title: String,
    /// Markdown 正文（本地图片使用相对文件名引用）；隔离时仅为安全提示。
    pub markdown: String,
    /// 旧剪藏公开内容被隔离时的原因；安全时为 `None`。
    pub quarantine: Option<QuarantineReason>,
    /// 需与 `.md` 同目录暂存的本地图片路径，供 `quiet import` 一并导入。
    pub assets: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
/// 导入进度。
pub struct ImportProgress {
    /// 已处理数量，含重复与失败。
    pub done: usize,
    /// 总数量。
    pub total: usize,
    /// 当前处理项的名称。
    pub current: String,
    /// 截至当前的重复数量。
    pub duplicates: usize,
    /// 截至当前的失败数量。
    pub failed: usize,
}

/// 可删重建缓存的占用（字节）：缩略图缓存与 SQLite 索引。
/// 两者都可由 `item.json` + 原始文件重建，清理绝不触碰用户数据。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheUsage {
    /// 缩略图缓存目录占用。
    pub thumbs_bytes: u64,
    /// SQLite 索引文件占用。
    pub index_bytes: u64,
}

impl CacheUsage {
    /// 两类缓存合计占用。
    pub fn total_bytes(&self) -> u64 {
        self.thumbs_bytes.saturating_add(self.index_bytes)
    }
}

/// 设置「磁盘空间」中可单独释放的一条离线视频（仅网页剪藏下载的视频）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleasableVideo {
    /// 所属条目 ID。
    pub item_id: ItemId,
    /// 条目内视频槽位 ID（如 `v0` / `v1`）。
    pub video_id: String,
    /// 本地视频文件实际字节数。
    pub bytes: u64,
}

/// 本地视频不可释放的保护类别；`None` 表示可释放的网页剪藏离线缓存。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoProtection {
    /// 本地导入的唯一原片（条目带 `source_path`）。
    LocalOriginal,
    /// 实况照片伴生视频（`is_live_photo` / `live_photo_video` / `files/live.*`）。
    LiveCompanion,
    /// 共享引用文件（条目带 `sources[]` 或多个硬链接）。
    SharedReference,
    /// 来源不明或文件状态异常，保守按不可释放处理。
    UnknownOrigin,
}

/// 「离线视频管理」弹窗中的一条本机视频（含可释放缓存与受保护原片/实况/共享文件）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OfflineVideoEntry {
    /// 所属条目 ID。
    pub item_id: ItemId,
    /// 条目内视频槽位 ID（如 `v0` / `v1`）。
    pub video_id: String,
    /// 剪藏标题。
    pub title: String,
    /// 来源平台标识（`x` / `bilibili` / `xiaohongshu` / `weibo` / `generic` 等）。
    pub platform: String,
    /// 视频原页或条目来源页，用于站点名兜底。
    pub page_url: String,
    /// 本地视频文件实际字节数。
    pub bytes: u64,
    /// 时长（毫秒）。
    pub duration_ms: u64,
    /// 条目添加时间（unix 毫秒）。
    pub added_at_ms: i64,
    /// 视频专属封面相对条目目录的路径（如 `files/videos/v1.jpg`）；无封面为 `None`。
    pub poster: Option<String>,
    /// 保护类别；`None` 表示可释放缓存。
    pub protection: Option<VideoProtection>,
}

/// 设置 → 磁盘空间：空间构成明细（方案 A，只读统计；回收站独立展示且不计入合计）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskSpaceReport {
    /// 剪藏离线视频（网页剪藏下载的本地视频文件）。
    pub clipped_video_bytes: u64,
    /// 网页快照与剪藏配图（文章正文 / 快照 / 内联图 / 封面等）。
    pub web_clip_bytes: u64,
    /// 本地图片及本地导入视频、实况伴生原件（用户原始素材，绝不清理）。
    pub local_images_bytes: u64,
    /// 外部图库 / iCloud 临时缓存（可重建：apple-photos/{thumbs,previews,videos}、video-thumbs）。
    pub external_cache_bytes: u64,
    /// 冗余与残留缓存（可安全清理：废弃 apple-photos/live 与非活动下载残片）。
    pub redundant_cache_bytes: u64,
    /// 主图库缩略图（自动预算管理，只读展示，不计入可清理）。
    pub library_thumbs_bytes: u64,
    /// 资料库记录（item.json、library.json、索引及其它元数据文件）。
    pub library_records_bytes: u64,
    /// 回收站占用字节（独立展示，不计入顶部总量）。
    pub trash_bytes: u64,
    /// 回收站条目数（独立展示，不计入顶部总量）。
    pub trash_count: usize,
    /// 顶部总量：不含回收站的其余七类之和。
    pub total_bytes: u64,
    /// 本次可安全清理的字节数（外部临时缓存 + 冗余残留）。
    pub safe_cleanable_bytes: u64,
    /// 扫描触及条目预算上限，统计不完整。
    pub truncated: bool,
    /// 可经二次确认释放的网页剪藏离线视频列表（严格排除本地原片/实况/共享/来源不明）。
    pub releasable_videos: Vec<ReleasableVideo>,
    /// 离线视频管理弹窗的全部本机视频（含受保护条目，用于逐条展示与保护锁标）。
    pub offline_videos: Vec<OfflineVideoEntry>,
}

impl DiskSpaceReport {
    /// 可释放离线视频的合计字节数。
    pub fn releasable_video_bytes(&self) -> u64 {
        self.releasable_videos
            .iter()
            .map(|video| video.bytes)
            .fold(0u64, u64::saturating_add)
    }

    /// 离线视频管理弹窗内的全部本机视频占用合计（可释放 + 受保护）。
    pub fn offline_video_bytes(&self) -> u64 {
        self.offline_videos
            .iter()
            .map(|video| video.bytes)
            .fold(0u64, u64::saturating_add)
    }
}

/// 一键「安全清理」的真实结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SafeCleanOutcome {
    /// 实际释放的总字节数。
    pub freed_bytes: u64,
    /// 实际删除的文件数量。
    pub removed_files: usize,
    /// 因活跃下载租约或占用中而跳过的数量。
    pub skipped_active: usize,
    /// 删除失败的数量（例如文件被其它程序占用）。
    pub failed: usize,
    /// 首个失败原因（如有）。
    pub error: Option<String>,
}

/// 二次确认「释放本地视频」的目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoReleaseTarget {
    /// 所属条目 ID。
    pub item_id: ItemId,
    /// 条目内视频槽位 ID。
    pub video_id: String,
}

/// 二次确认「释放本地视频」的真实结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoReleaseOutcome {
    /// 实际释放的总字节数。
    pub released_bytes: u64,
    /// 实际释放的视频槽位数量。
    pub released_count: usize,
    /// 复核后被排除（非网页剪藏/本地原片/实况/共享/来源不明等）而跳过的数量。
    pub skipped_ineligible: usize,
    /// 删除失败的槽位数量。
    pub failed: usize,
    /// 首个错误原因（如有）。
    pub error: Option<String>,
    /// 实际成功释放的目标槽位列表（界面据此即时移除对应行与刷新）。
    pub released_targets: Vec<VideoReleaseTarget>,
}

#[derive(Debug, Clone, Default)]
/// 导入结果。
pub struct ImportReport {
    /// 新增条目数。
    pub imported: usize,
    /// 新增条目 ID 列表（供自动归入目标文件夹等后续操作）。
    pub imported_ids: Vec<ItemId>,
    /// 重复条目数。
    pub duplicates: usize,
    /// 失败项及原因：`(文件名, 原因)`。
    pub failed: Vec<(String, String)>,
}

/// 部分更新；只改传了 `Some` 的字段。
///
/// `add_tags` / `remove_tags` 与 `tags` 互斥；
/// `add_folders` / `remove_folders` 与 `folders` 互斥。
#[derive(Debug, Clone, Default)]
pub struct Patch {
    /// 新标题。
    pub title: Option<String>,
    /// 新备注。
    pub note: Option<String>,
    /// 整体替换标签。
    pub tags: Option<Vec<String>>,
    /// 追加标签。
    pub add_tags: Vec<String>,
    /// 移除标签。
    pub remove_tags: Vec<String>,
    /// 整体替换所属文件夹。
    pub folders: Option<Vec<FolderId>>,
    /// 追加所属文件夹（不覆盖已有归属）。
    pub add_folders: Vec<FolderId>,
    /// 移除所属文件夹。
    pub remove_folders: Vec<FolderId>,
    /// 收藏状态。
    pub favorite: Option<bool>,
    /// 条目状态。
    pub status: Option<ItemStatus>,
    /// 来源路径（空串表示清空，仅记录，不做引用）。
    pub source_path: Option<String>,
    /// 来源链接（空串表示清空）。
    pub source_url: Option<String>,
    /// 已读状态。
    pub read: Option<bool>,
    /// 阅读进度（0.0–1.0）。
    pub read_progress: Option<f32>,
    /// 整体替换划词高亮列表。
    pub highlights: Option<Vec<Highlight>>,
    /// 按批注 ID 的增量写操作（Add / Update / Delete）：在写入锁内合并到最新
    /// `item.json`，主窗口与独立阅读窗并发写批注时互不覆盖丢数据。
    pub highlight_ops: Vec<HighlightOp>,
    /// 整体替换图片标注列表。
    pub image_notes: Option<Vec<ImageNote>>,
    /// 整体替换视频时间线笔记列表。
    pub video_notes: Option<Vec<VideoNote>>,
    /// 内部撤销恢复：这些 ID 视为被删历史原记录插回（不计入新增上限，不截断历史超限文字/条数）。
    #[doc(hidden)]
    pub restored_image_note_ids: Vec<String>,
    /// 内部撤销恢复：这些 ID 视为被删历史原记录插回（不计入新增上限，不截断历史超限文字/条数）。
    #[doc(hidden)]
    pub restored_video_note_ids: Vec<String>,
    /// 整体替换正文图片宽度比例表；空表即全部恢复默认 100%。
    pub image_widths: Option<std::collections::BTreeMap<String, u8>>,
    /// 清空失败外链图片记录，并持久记住用户已关闭提示（写入 `item.json`）。
    pub clear_failed_images: bool,
    /// 图库星级评分：`0` 清除评分，`1..=5` 设置对应星级。
    pub rating: Option<u8>,
}

/// 高亮 / 批注的按 ID 增量写操作：多窗口并发写库只动自己改的那一条。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HighlightOp {
    /// 新增或按 ID 插入（同 ID 已存在则替换，保证幂等）。
    Add(Highlight),
    /// 按 ID 更新整条批注（同 ID 不存在时插入，避免并发新增后更新丢失）。
    Update(Highlight),
    /// 按 ID 删除；不存在时安全无操作。
    Delete(String),
}

/// 高亮 / 批注的按 ID 增量写操作集合（`Patch::highlight_ops` 载荷）。
///
/// 不变量：在写入锁内对最新 `item.json` 逐条应用；绝不读取调用方内存里的旧
/// 整组列表覆盖磁盘。乱序重复应用同一条 `Add` / `Update` 结果一致（幂等），
/// `Delete` 对不存在 ID 安全无操作。
pub type HighlightOps = Vec<HighlightOp>;

/// 计算把 `target` 变成 `current` 的增量操作（用于撤销 / 重做与整组恢复）：
/// - 删除 `current` 里已不存在的 ID；
/// - 新增或改写 `current` 里内容不同的条目。
///
/// 输出顺序稳定：先删除（按 `current` 顺序），再新增/更新（按 `target` 顺序）。
pub fn highlight_ops_between(current: &[Highlight], target: &[Highlight]) -> HighlightOps {
    let mut ops = Vec::new();
    for hl in current {
        if !target.iter().any(|next| next.id == hl.id) {
            ops.push(HighlightOp::Delete(hl.id.clone()));
        }
    }
    for hl in target {
        match current.iter().find(|prev| prev.id == hl.id) {
            Some(prev) if prev == hl => {}
            Some(_) => ops.push(HighlightOp::Update(hl.clone())),
            None => ops.push(HighlightOp::Add(hl.clone())),
        }
    }
    ops
}

/// 整库回收站快照。主键去重，类型和删除时间也参与复核，防止恢复后再次移入。
pub type TrashSnapshot = std::collections::BTreeMap<ItemId, (ItemKind, i64)>;

/// 云同步协议。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncProvider {
    /// WebDAV。
    WebDav,
    /// S3 兼容对象存储。
    S3,
}

/// 一次云同步请求的远端目标与凭据（仅内存传入；`Debug` 脱敏）。
#[derive(Clone, PartialEq, Eq)]
pub struct CloudSyncTarget {
    /// 协议。
    pub provider: CloudSyncProvider,
    /// WebDAV 根地址或 S3 服务端点。
    pub endpoint: String,
    /// S3 存储桶（WebDAV 忽略）。
    pub bucket: String,
    /// S3 区域（空值回退 `auto`）。
    pub region: String,
    /// S3 对象前缀（空值回退 `fullfold`）。
    pub prefix: String,
    /// S3 寻址方式覆盖；`None` 自动选择。
    pub path_style: Option<bool>,
    /// WebDAV 用户名或 S3 Access Key ID。
    pub username: String,
    /// WebDAV 密码或 S3 Secret Key。
    pub secret: String,
    /// S3 临时凭据会话令牌（可选）。
    pub session_token: Option<String>,
}

impl std::fmt::Debug for CloudSyncTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudSyncTarget")
            .field("provider", &self.provider)
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("prefix", &self.prefix)
            .field("path_style", &self.path_style)
            .field("username", &"<redacted>")
            .field("secret", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// 云同步连接/执行动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncAction {
    /// 创建云端图库：启用本机同步并把当前图库同步到所选远端。
    Create,
    /// 加入已有云端图库：仅空图库可用，不覆盖远端。
    Join,
    /// 使用已有同步状态连接并双向同步。
    SyncNow,
    /// 单独重试被隔离的超预算条目后继续同步。
    RetryBlocked,
}

/// 云同步后台阶段。上传计数由已准备的实际批次产生。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncProgress {
    /// 正在验证连接并准备同步。
    Connecting,
    /// 正在拉取远端变更。
    Pulling,
    /// 正在检查本地待发变更并准备附件快照，批次总量尚未确定。
    PreparingPush {
        /// 本轮批次序号（从 1 开始，不是远端设备批次序号）。
        batch: usize,
    },
    /// 本批上传及收尾进度。
    Pushing(CloudSyncPushProgress),
    /// 正在重试超预算条目。
    RetryingBlocked,
    /// 任务已排队，调度器正在遵守云服务的限流等待时间。
    WaitingForRateLimit {
        /// 调度器安排的剩余等待时间。
        delay: std::time::Duration,
    },
    /// 正在读取同步完成后的本地状态。
    CheckingStatus,
}

/// 本批上传及提交的阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncPushPhase {
    /// 逐个确认远端附件，上传缺失或内容不匹配的对象。
    Attachments,
    /// 写入并验证批次，发布设备进度。
    PublishingBatch,
    /// 正在准备或发布轻量目录。总量在发布方案准备好后才可知。
    PublishingCatalog(Option<CloudSyncCatalogProgress>),
    /// 正在归档本地基线和待发队列。
    Archiving,
    /// 远端发布和本地归档均已成功。
    Complete,
}

/// 当前目录发布尝试已确认写入的对象数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudSyncCatalogProgress {
    /// 从 1 开始。清单遇到并发冲突时，下一次发布使用新的尝试号。
    pub attempt: usize,
    /// 本次尝试已写入的预览、页、成员指针和清单数。
    pub written: usize,
    /// 本次尝试计划写入的对象数，含最后条件提交的清单。
    pub total: usize,
}

/// 准确到当前批次。后续批次取决于附件预算、并发本地编辑和拉取结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudSyncPushProgress {
    /// 本轮批次序号，从 1 开始。
    pub batch: usize,
    /// 当前阶段。
    pub phase: CloudSyncPushPhase,
    /// 本批条目数，不含图库配置与清空命令。
    pub items_total: usize,
    /// 本批附件均已确认的条目数。纯元数据条目在批次提交完成后计入。
    pub items_ready: usize,
    /// 本轮已发布并归档的条目数。
    pub run_items_committed: usize,
    /// 本批引用的去重附件数。
    pub attachments_total: usize,
    /// 本批已确认在云端且已记录本地进度的附件数。
    pub attachments_ready: usize,
    /// 本批去重附件总字节数。
    pub attachment_bytes_total: u64,
    /// 本批已就绪的附件字节数，包含复用的远端附件。
    pub attachment_bytes_ready: u64,
    /// 本批在本轮实际成功写入且已记录进度的附件字节数。
    pub attachment_bytes_uploaded: u64,
    /// 本轮跨批累计实际上传的附件字节数，用于计算上传速度。
    pub run_attachment_bytes_uploaded: u64,
}

/// 云同步本地状态快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudSyncStatus {
    /// 本机图库是否已显式启用同步。
    pub enabled: bool,
    /// 同步绑定的图库 ID。
    pub library_id: Option<String>,
    /// 本设备同步 ID。
    pub device_id: Option<String>,
    /// 待发变更数（含被隔离项与上次上传失败保留的 inflight 变更）。
    pub pending_changes: usize,
    /// 被隔离的超预算条目数。
    pub blocked_changes: usize,
    /// 进行中批次序号（若有）。
    pub inflight_seq: Option<u64>,
    /// 下一个批次序号。
    pub next_batch_seq: u64,
}

/// 一次云同步执行的结果摘要（不包含凭据）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudSyncSummary {
    /// 上传批次数。
    pub pushed_batches: usize,
    /// 上传变更条数。
    pub pushed_changes: usize,
    /// 本次实际上传的附件数。
    pub uploaded_attachments: usize,
    /// 拉取应用批次数。
    pub pulled_batches: usize,
    /// 拉取应用变更条数。
    pub pulled_changes: usize,
    /// 新建到本机的条目数。
    pub items_created: usize,
    /// 更新到本机的条目数。
    pub items_updated: usize,
    /// 合并产生的冲突次数。
    pub conflicts: usize,
    /// 当前被隔离的条目数。
    pub blocked_changes: usize,
    /// 本轮分批收取暂停后仍未拉取的远端批次数。
    pub remaining_batches: usize,
    /// 本轮后仍未补齐原件的清空恢复任务数。
    pub remaining_recovery: usize,
    /// 执行后的本地同步状态。
    pub status: CloudSyncStatus,
    /// 非致命提示（如仅剩被隔离条目）。
    pub warnings: Vec<String>,
}

/// 本地同步冲突原稿类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncConflictKind {
    /// 标题双方原稿冲突。
    Title,
    /// 附件/正文冲突副本。
    Attachment,
}

/// 一条可查看/处理的本地同步冲突原稿。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudSyncConflict {
    /// 稳定冲突 ID。
    pub id: String,
    /// 所属条目 ID。
    pub item_id: ItemId,
    /// 条目当前标题。
    pub item_title: String,
    /// 冲突类型。
    pub kind: CloudSyncConflictKind,
    /// 当前展示标题（标题冲突用）。
    pub current_title: Option<String>,
    /// 冲突双方/多方的原始标题（标题冲突用）。
    pub original_titles: Vec<String>,
    /// 冲突副本在条目目录内的相对路径（附件冲突用）。
    pub relative_path: Option<String>,
    /// 冲突副本绝对路径（附件冲突用）。
    pub file_path: Option<PathBuf>,
    /// 冲突副本字节数。
    pub bytes: u64,
}

/// 云同步目录（WebDAV 同步目录 / S3 对象前缀）的只读检查结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncDirectoryState {
    /// 目录/前缀不存在。
    Missing,
    /// WebDAV 目录存在且为空（可由确认后的新建安全复用）。
    Empty,
    /// 已存在合法的 v2 云端图库。
    LibraryExists,
    /// 位置被文件占用、包含其他对象/目录，或目录类型不符。
    Occupied,
}

/// 云同步位置下一层读到的一个可用云端图库（只读发现）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudSyncLibraryEntry {
    /// 人可读名称：目录名/前缀末段；旧根目录库使用路径名。
    pub name: String,
    /// 精确云端位置：WebDAV 同步目录名（根目录为空串）或 S3 对象前缀（根目录为空串）。
    pub location: String,
    /// 云端库头里的图库 ID。
    pub library_id: String,
}

/// 一层范围内的只读云端图库发现结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudSyncLibraryList {
    /// 读到有效图库库头且协议可用的图库，按名称与位置排序。
    pub libraries: Vec<CloudSyncLibraryEntry>,
    /// 受请求/条目上限、分页或子目录权限限制未完全列举；不得当作空结果。
    pub truncated: bool,
}

/// 只读检查远端目标目录的结果（不写远端）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudSyncTargetInspection {
    /// 目录/前缀状态。
    pub directory: CloudSyncDirectoryState,
    /// 已存在云端图库的 ID（如有）。
    pub library_id: Option<String>,
    /// 云端活跃条目数（能读到轻量目录清单时提供）。
    pub active_items: Option<usize>,
    /// 云端回收站条目数（能读到轻量目录清单时提供）。
    pub trashed_items: Option<usize>,
}

/// 本机当前图库的只读摘要（用于非空库加入/合并提示）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudSyncLocalSummary {
    /// 活跃条目数。
    pub active_items: usize,
    /// 回收站条目数。
    pub trashed_items: usize,
    /// 是否有文件夹/标签/标签样式等图库配置。
    pub has_config: bool,
}

/// 待上传条目的类型（仅展示用，不含路径/凭据）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncPendingKind {
    /// 文章。
    Article,
    /// 图片。
    Image,
    /// 视频剪藏（仅元数据/封面等）。
    Video,
    /// 图库配置（文件夹/标签/样式）。
    Library,
    /// 清空操作（v2 Purge）。
    Purge,
    /// 条目不可读或已不存在。
    Unknown,
}

/// 待上传条目的当前状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncPendingState {
    /// 普通等待上传。
    Pending,
    /// 被隔离（超预算/校验失败等），需要单独处理。
    Blocked,
}

/// 一条待上传条目摘要（不含绝对路径或凭据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudSyncPendingItem {
    /// 条目 ID（特殊项为保留 ID）。
    pub item_id: String,
    /// 可读标题或类型标签。
    pub title: String,
    /// 类型。
    pub kind: CloudSyncPendingKind,
    /// 当前状态。
    pub state: CloudSyncPendingState,
    /// 被隔离原因（普通等待项为空）。
    pub reason: Option<String>,
}

/// 有限条待上传清单与总数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudSyncPendingList {
    /// 待上传总数（含被隔离项与失败后保留的 inflight 批次变更）。
    pub total: usize,
    /// 被隔离项数。
    pub blocked: usize,
    /// 本次返回的清单（最多 `limit` 条）。
    pub entries: Vec<CloudSyncPendingItem>,
}

/// 合并本机准备进度（首次全量下载不受日常 150 秒时限约束）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudSyncMergeProgress {
    /// 只读下载并收敛云端图库。
    DownloadingCloud {
        /// 已应用批次数。
        batches: usize,
        /// 已拉取变更数。
        changes: usize,
    },
    /// 读取本机原图库并生成合并计划。
    ReadingLocal,
    /// 生成新合并图库并导入本机内容。
    Importing {
        /// 已导入条目数。
        done: usize,
        /// 本机需导入条目总数。
        total: usize,
    },
    /// 本机准备完成，等待用户选择同步方式。
    Prepared,
}

/// 合并预览（第一次确认所需，不包含云端写入结果）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CloudSyncMergePreview {
    /// 本机原图库名称。
    pub source_library_name: String,
    /// 云端图库 ID。
    pub cloud_library_id: String,
    /// 云端活跃条目数。
    pub cloud_active_items: usize,
    /// 云端回收站条目数。
    pub cloud_trashed_items: usize,
    /// 本机活跃条目数。
    pub source_active_items: usize,
    /// 本机回收站条目数（保留原库，不并入）。
    pub source_trashed_items: usize,
    /// 直接新增到合并图库的条目数。
    pub direct_new: usize,
    /// 同 ID 内容不同、保留双方（本机版本另存新 ID）数。
    pub same_id_conflict_rekey: usize,
    /// 云端历史曾清空 ID、本机版本另存新 ID（不复活）数。
    pub cloud_purged_rekey: usize,
    /// 完全相同跳过数。
    pub identical_skipped: usize,
    /// 本机回收站留原库不合并数。
    pub source_trash_skipped: usize,
    /// 疑似同内容不同 ID 的组数（均保留，不重复计数）。
    pub suspected_duplicate_groups: usize,
    /// 复用云端已有同路径文件夹数。
    pub folders_reused: usize,
    /// 需要新建的文件夹数。
    pub folders_created: usize,
    /// 新增标签数。
    pub tags_added: usize,
    /// 合并/新增的标签样式数。
    pub tag_styles_changed: usize,
    /// 预计上传条目条数（不含图库配置变更）。
    pub upload_items: usize,
    /// 预计上传附件字节数（按内容哈希去重估算）。
    pub upload_bytes: u64,
    /// 预计上传批次数（含图库配置批次，按现有协议预算估算）。
    pub upload_batches: usize,
    /// 预计会超单条/单批附件预算而需要隔离的条目数（如能预判）。
    pub oversized_items: usize,
}

/// 合并准备完成后返回给界面的结果（仍在上传前）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CloudSyncMergeResult {
    /// 第一次确认时的预览分类计数。
    pub preview: CloudSyncMergePreview,
    /// 新合并图库的图库 ID。
    pub merge_library_id: String,
    /// 新合并图库的本地名称。
    pub merge_library_name: String,
    /// 已在本机导入的新增/另存条目数。
    pub imported_items: usize,
    /// 跳过的完全相同条目数。
    pub skipped_identical: usize,
    /// 同 ID 冲突另存新 ID 数。
    pub same_id_conflict_rekey: usize,
    /// 历史清空 ID 另存新 ID 数。
    pub purged_rekey: usize,
    /// 保留在原库的本机回收站条目数。
    pub source_trash_skipped: usize,
    /// 原图库名称（用于结果提示）。
    pub source_library_name: String,
}

/// 云同步错误分类（用于界面与持久化的非敏感摘要）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudSyncErrorKind {
    /// 离线/网络中断/超时。
    Offline,
    /// 授权失效，需要重新填写凭据。
    NeedsAuth,
    /// 权限不足（无权写入/读取）。
    PermissionDenied,
    /// 云端空间不足/配额已满。
    SpaceFull,
    /// 被服务端限流，需要等待后重试。
    RateLimited,
    /// 条目超限或被隔离。
    Blocked,
    /// 未知失败。
    Unknown,
}

/// 把核心云同步错误归类为稳定的非敏感类别。
pub fn classify_cloud_sync_error(error: &CoreError) -> CloudSyncErrorKind {
    if error.cloud_sync_auth_failed() {
        return CloudSyncErrorKind::NeedsAuth;
    }
    if error.cloud_sync_retry_after().is_some() {
        return CloudSyncErrorKind::RateLimited;
    }
    let text = error.to_string();
    if text.contains("限流")
        || text.contains("HTTP 429")
        || text.contains("TooManyRequests")
        || text.contains("SlowDown")
        || matches!(error, CoreError::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock)
    {
        return CloudSyncErrorKind::RateLimited;
    }
    if text.contains("空间不足")
        || text.contains("StorageFull")
        || text.contains("HTTP 507")
        || text.contains("配额")
        || text.contains("Quota")
        || text.contains("InsufficientStorage")
        || matches!(error, CoreError::Io(io) if io.kind() == std::io::ErrorKind::StorageFull)
    {
        return CloudSyncErrorKind::SpaceFull;
    }
    if text.contains("认证失败")
        || text.contains("授权失效")
        || text.contains("凭据无效")
        || text.contains("InvalidAccessKey")
        || text.contains("SignatureDoesNotMatch")
        || text.contains("ExpiredToken")
        || text.contains("InvalidToken")
        || text.contains("TokenRefreshRequired")
    {
        return CloudSyncErrorKind::NeedsAuth;
    }
    if text.contains("权限不足")
        || text.contains("无权限")
        || text.contains("无权访问")
        || text.contains("HTTP 403")
        || text.contains("Permission")
        || text.contains("AccessDenied")
    {
        return CloudSyncErrorKind::PermissionDenied;
    }
    if text.contains("隔离")
        || text.contains("超过")
        || text.contains("超限")
        || text.contains("超预算")
        || text.contains("超出")
        || text.contains("预算")
    {
        return CloudSyncErrorKind::Blocked;
    }
    match error {
        CoreError::Io(io) => match io.kind() {
            std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::NotConnected
            | std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::UnexpectedEof
            | std::io::ErrorKind::HostUnreachable
            | std::io::ErrorKind::NetworkUnreachable
            | std::io::ErrorKind::NetworkDown => CloudSyncErrorKind::Offline,
            _ if text.contains("网络失败")
                || text.contains("网络请求失败")
                || text.contains("无法连接")
                || text.contains("连接失败")
                || text.contains("连接中断")
                || text.contains("连接重置")
                || text.contains("连接超时")
                || text.contains("超时")
                || text.contains("域名解析")
                || text.contains("无法解析")
                || text.contains("离线")
                || text.contains("timed out")
                || text.contains("dns") => CloudSyncErrorKind::Offline,
            _ => CloudSyncErrorKind::Unknown,
        },
        _ => CloudSyncErrorKind::Unknown,
    }
}

/// Fullfold核心库接口；所有方法均为阻塞调用。
pub trait Backend {
    /// 图库基本信息。
    fn info(&self) -> LibraryInfo;
    /// 读取条目的 AI 对话结构化归档；普通条目或未接入实现返回 `None`。
    fn item_chat(&self, _id: &ItemId) -> Result<Option<crate::chat::ChatArchive>> {
        Ok(None)
    }
    /// 侧栏计数。
    fn counts(&self) -> Result<Counts>;
    /// 按空间范围过滤的侧栏计数。
    fn counts_for(&self, scope: Option<ScopeFilter>) -> Result<Counts> {
        let _ = scope;
        self.counts()
    }

    /// 分页查询。
    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page>;
    /// 批量查询当前未删除条目中以指定前缀开头的非空 `source_path`（去重）。
    fn source_paths_with_prefix(&self, prefix: &str) -> Result<Vec<String>> {
        let _ = prefix;
        Ok(Vec::new())
    }

    /// 全局搜索面板：标题/元数据命中与正文命中两组。
    ///
    /// 只使用 `text` 与 `scope`；`per_group` 限制每组返回条数，
    /// 总数由 `title_total` / `body_total` 单独给出。
    /// 默认实现退回普通查询（正文组为空），供不支持正文索引的后端使用。
    fn search_groups(
        &self,
        text: &str,
        scope: Option<ScopeFilter>,
        per_group: usize,
    ) -> Result<SearchGroups> {
        let page = self.query(
            &Filter {
                text: text.to_string(),
                scope,
                ..Filter::default()
            },
            Sort::AddedDesc,
            0,
            per_group,
        )?;
        Ok(SearchGroups {
            title_hits: page.items,
            title_total: page.total,
            ..SearchGroups::default()
        })
    }

    /// 全部批注记录（空查询浏览）：按真实条目高亮/批注记录返回，`limit` 限制返回条数。
    /// 默认无批注索引的后端返回空。
    fn all_annotations(
        &self,
        scope: Option<ScopeFilter>,
        limit: usize,
    ) -> Result<(Vec<AnnotationHit>, usize)> {
        let _ = (scope, limit);
        Ok((Vec::new(), 0))
    }

    /// 全部文件夹（空查询浏览或类型筛选）：返回真实文件夹名、路径与条目数。
    /// 默认实现回退到 [`Backend::folders_for`]，不支持的后端返回空。
    fn all_folders(
        &self,
        scope: Option<ScopeFilter>,
        limit: usize,
    ) -> Result<(Vec<FolderHit>, usize)> {
        let folders = self.folders_for(scope)?;
        let total = folders.len();
        let hits = folders
            .into_iter()
            .take(limit.max(1))
            .map(|folder| FolderHit {
                id: folder.id,
                name: folder.name,
                path: String::new(),
                item_count: folder.item_count,
                scope: scope.unwrap_or_default(),
            })
            .collect();
        Ok((hits, total))
    }

    /// 主色元数据后台回填：最多处理 `limit` 条旧版本条目，返回实际处理数；0 表示已完成。
    /// 未实现主色版本的演示 / 内存后端恒返回 0。
    fn backfill_palette_step(&self, limit: usize) -> Result<usize> {
        let _ = limit;
        Ok(0)
    }

    /// 正文索引后台回填：最多处理 `limit` 条，返回实际处理数；0 表示已回填完成。
    /// 未实现正文索引的后端恒返回 0。
    fn backfill_body_step(&self, limit: usize) -> Result<usize> {
        let _ = limit;
        Ok(0)
    }
    /// 读取单条完整信息。
    fn item(&self, id: &ItemId) -> Result<Item>;
    /// 读取 EXIF；读不到返回空字段。
    fn exif(&self, id: &ItemId) -> Result<Exif>;

    /// 导入；唯一有副作用的批量操作，失败不中断整批。
    fn import(
        &self,
        sources: Vec<ImportSource>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport>;

    /// 可取消导入：每处理一项检查一次取消旗标；取消后已导入的条目保留。
    /// 默认实现退化为不可取消的 [`Backend::import`]（演示 / 假后端无需逐项中断）。
    fn import_cancelable(
        &self,
        sources: Vec<ImportSource>,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        let _ = cancel;
        self.import(sources, progress)
    }

    /// 可删重建缓存的占用（缩略图 / 索引），供「设置 → 存储与数据」展示。
    fn cache_usage(&self) -> Result<CacheUsage> {
        Err(CoreError::Unsupported(
            "当前后端不统计缓存占用".to_string(),
        ))
    }

    /// 一键清理可删重建的缓存（缩略图），返回释放的字节数。
    fn clear_cache(&self) -> Result<u64> {
        Err(CoreError::Unsupported("当前后端不支持清理缓存".to_string()))
    }

    /// 设置 → 磁盘空间：只读扫描空间构成明细（方案 A）。
    ///
    /// 默认实现：不支持的后端返回 `Unsupported`。
    fn disk_space_report(&self) -> Result<DiskSpaceReport> {
        Err(CoreError::Unsupported(
            "当前后端不支持磁盘空间统计".to_string(),
        ))
    }

    /// 设置 → 磁盘空间：一键安全清理未占用、可重建的外部临时缓存与残留，绝不清理主库缩略图。
    fn safe_clean(&self) -> Result<SafeCleanOutcome> {
        Err(CoreError::Unsupported(
            "当前后端不支持安全清理".to_string(),
        ))
    }

    /// 设置 → 磁盘空间：按二次确认目标释放网页剪藏下载的离线视频（保留条目/封面/正文/高亮）。
    ///
    /// 后台必须在写锁内重新核验每个目标仍属于网页剪藏下载的离线视频；本地导入原片、
    /// 实况伴生视频、共享引用与来源不明视频一律跳过。
    fn release_offline_videos(&self, targets: &[VideoReleaseTarget]) -> Result<VideoReleaseOutcome> {
        let _ = targets;
        Err(CoreError::Unsupported(
            "当前后端不支持释放离线视频".to_string(),
        ))
    }

    /// 本地多层文件夹导入预检（只读扫描文件数/体积/重复预估/磁盘空间）。
    #[cfg(not(target_family = "wasm"))]
    fn scan_folder_import(
        &self,
        _source_root: &std::path::Path,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<crate::folder_import::FolderScan> {
        Err(CoreError::Unsupported(
            "当前后端不支持文件夹导入预检".to_string(),
        ))
    }

    /// Eagle 图库只读预检（元数据、可见素材数与重复预估）。
    #[cfg(not(target_family = "wasm"))]
    fn scan_eagle_import(
        &self,
        _library_root: &std::path::Path,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<crate::folder_import::EagleScan> {
        Err(CoreError::Unsupported(
            "当前后端不支持从 Eagle 导入预检".to_string(),
        ))
    }

    /// 多层文件夹批量导入（保留相对目录、流式复制、SHA-256 去重、可取消）。
    #[cfg(not(target_family = "wasm"))]
    fn import_folder_tree(
        &self,
        _options: &crate::folder_import::FolderImportOptions,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(crate::folder_import::MigrationProgress),
    ) -> Result<crate::folder_import::MigrationReport> {
        Err(CoreError::Unsupported(
            "当前后端不支持文件夹批量导入".to_string(),
        ))
    }

    /// Eagle 图库一键全量迁入（原件 + 文件夹树 + 标签/备注/来源链接/评分）。
    #[cfg(not(target_family = "wasm"))]
    fn import_eagle_library(
        &self,
        _options: &crate::folder_import::EagleImportOptions,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(crate::folder_import::MigrationProgress),
    ) -> Result<crate::folder_import::MigrationReport> {
        Err(CoreError::Unsupported(
            "当前后端不支持从 Eagle 导入".to_string(),
        ))
    }

    /// 整库无锁定导出预检（活跃条目、预计文件数/体积与目标磁盘空间）。
    #[cfg(not(target_family = "wasm"))]
    fn scan_library_export(&self, _dest: &std::path::Path, _markdown: bool) -> Result<crate::library_export::ExportScan> {
        Err(CoreError::Unsupported(
            "当前后端不支持整库导出预检".to_string(),
        ))
    }

    /// 整库无锁定导出（原始无损层 + 可选 Markdown 层 + manifest + checksums + README + 可选 ZIP）。
    #[cfg(not(target_family = "wasm"))]
    fn export_library(
        &self,
        _dest: &std::path::Path,
        _options: &crate::library_export::LibraryExportOptions,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(crate::folder_import::MigrationProgress),
    ) -> Result<crate::library_export::LibraryExportReport> {
        Err(CoreError::Unsupported(
            "当前后端不支持整库导出".to_string(),
        ))
    }

    /// 开发版测试样例：播种（清单齐全时零写入）。仅开发版构建存在。
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
    fn dev_samples_seed(
        &self,
        ffmpeg: Option<&std::path::Path>,
    ) -> Result<crate::dev_samples::DevSeedOutcome> {
        let _ = ffmpeg;
        Err(CoreError::Unsupported("当前后端不支持开发样例种子".to_string()))
    }
    /// 开发版测试样例：按清单精确清理。仅开发版构建存在。
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
    fn dev_samples_reset(&self) -> Result<usize> {
        Err(CoreError::Unsupported("当前后端不支持开发样例种子".to_string()))
    }
    /// 开发版测试样例：读取清单（状态展示用）。仅开发版构建存在。
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
    fn dev_samples_manifest(&self) -> Option<crate::dev_samples::DevSamplesManifest> {
        None
    }
    /// 保存浏览器捕获的图片或文章；逐图下载失败只记入报告，不中断整单。
    fn save_capture(
        &self,
        payload: &CapturePayload,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport>;
    /// 按规范化来源链接查找已存在的普通文章条目（不含回收站与 AI 对话条目）。
    fn find_article_by_source_url(&self, _source_url: &str) -> Result<Option<ItemId>> {
        Ok(None)
    }
    /// 预演旧剪藏重抓的差异与批注保留情况（不写盘、不下载图片），供桌面端询问弹窗使用。
    fn preview_article_recapture(
        &self,
        _existing: &ItemId,
        _payload: &CapturePayload,
    ) -> Result<crate::recapture::RecapturePreview> {
        Err(CoreError::Unsupported(
            "当前后端不支持重抓差异预演".to_string(),
        ))
    }
    /// 按用户选择应用旧剪藏重抓：覆盖原剪藏（先自动备份并重锚批注）或新建一条剪藏。
    fn apply_article_recapture(
        &self,
        _existing: &ItemId,
        _payload: &CapturePayload,
        _choice: crate::recapture::RecaptureChoice,
        _progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        Err(CoreError::Unsupported(
            "当前后端不支持重抓覆盖或新建".to_string(),
        ))
    }
    /// 探测文章正文配图状态（只读，不写库、不联网、不复制文件）。
    ///
    /// 仅支持当前库中未进回收站的文章；`dests` 为相对文章条目的图片目标
    /// （例如 `files/inline/ab12cd34.jpg`）。单个目标不可用时以 `Unusable` 返回原因。
    /// 图库已有同图但当前库当前文章出处尚未记录时返回 `InGalleryUnlinked`，不会在浏览时
    /// 自动写库；需用户显式采纳（`adopt_article_image`）或确认恢复时再幂等补记出处。
    fn article_image_statuses(
        &self,
        article_id: &ItemId,
        dests: &[String],
    ) -> Result<Vec<ArticleImageStatus>> {
        let _ = (article_id, dests);
        Err(CoreError::Unsupported(
            "当前后端不支持探测正文配图状态".to_string(),
        ))
    }
    /// 把当前库有效文章的一张已存正文配图以硬链接加入图库。
    ///
    /// 新图库条目进入收件箱、不继承文章标签、保留真实来源；原始字节哈希命中的
    /// 已有图库图片直接返回 `AlreadyInGallery`，回收站中的返回 `InTrash`（不自动恢复）；
    /// 文件系统不支持硬链接时返回 `LinkUnsupported`，绝不静默复制原件或恢复条目。
    fn adopt_article_image(
        &self,
        article_id: &ItemId,
        dest: &str,
    ) -> Result<AdoptImageOutcome> {
        let _ = (article_id, dest);
        Err(CoreError::Unsupported(
            "当前后端不支持把正文配图加入图库".to_string(),
        ))
    }
    /// 用户明确选择「保存副本」后，重新校验来源与去重，再复制一份独立原件加入图库。
    ///
    /// 仅在硬链接不可用且用户显式确认后调用；返回结果语义与硬链接加入一致。
    fn save_article_image_copy(
        &self,
        article_id: &ItemId,
        dest: &str,
    ) -> Result<AdoptImageOutcome> {
        let _ = (article_id, dest);
        Err(CoreError::Unsupported(
            "当前后端不支持保存正文配图副本".to_string(),
        ))
    }
    /// 用户确认恢复回收站中与当前正文配图同内容的图库条目，并幂等补齐该出处。
    ///
    /// 恢复前必须核对条目真实原件与当前正文配图字节一致；异源、损坏或缺失时
    /// 不恢复也不写出处。恢复成功但补出处失败时，下次重试可幂等补齐。
    fn restore_adopted_image(
        &self,
        article_id: &ItemId,
        dest: &str,
        item_id: &ItemId,
    ) -> Result<()> {
        let _ = (article_id, dest, item_id);
        Err(CoreError::Unsupported(
            "当前后端不支持从剪藏恢复图库图片".to_string(),
        ))
    }
    /// 批量把已存正文配图加入图库（逐项复用单张采纳、去重与出处记录）。
    ///
    /// 任一项失败不影响其余项；结果按请求顺序返回。
    fn adopt_article_images(&self, targets: &[(ItemId, String)]) -> Result<AdoptBatchResult> {
        let mut items = Vec::with_capacity(targets.len());
        for (article_id, dest) in targets {
            let outcome = self
                .adopt_article_image(article_id, dest)
                .map_err(|error| error.to_string());
            items.push(AdoptBatchItem {
                article_id: article_id.clone(),
                dest: dest.clone(),
                outcome,
            });
        }
        Ok(AdoptBatchResult { items })
    }
    /// 解析图库图片的出处列表：跨库引用、已删除文章与已不在正文中的配图会被过滤。
    fn item_sources(&self, gallery_item_id: &ItemId) -> Result<Vec<ResolvedItemSource>> {
        let _ = gallery_item_id;
        Ok(Vec::new())
    }
    /// 派生读取全部剪藏正文配图目录（只读，不写图库、不联网）。
    fn clip_images(&self) -> Result<ClipImageCatalog> {
        Ok(ClipImageCatalog::default())
    }
    /// 按偏移分页读取剪藏正文配图目录（只读派生索引，不写图库、不联网）。
    ///
    /// 默认实现复用 [`Backend::clip_images`]；真实后端从派生索引分页并报告待增量加载文章数。
    fn clip_images_page(&self, offset: usize, limit: usize) -> Result<ClipImagePage> {
        let catalog = self.clip_images()?;
        let total = catalog.entries.len();
        let limit = limit.max(1);
        let entries: Vec<_> = catalog.entries.into_iter().skip(offset).take(limit).collect();
        let next_offset = (offset + entries.len() < total).then_some(offset + entries.len());
        Ok(ClipImagePage {
            entries,
            total,
            next_offset,
            pending_articles: 0,
            unreadable_articles: catalog.unreadable_articles,
        })
    }
    /// 按偏移分页读取剪藏正文配图目录，并明确第一页是否重置 unreadable 轮转游标。
    ///
    /// 显式刷新/打开第一页传 `true`；自动增量刷新第一页传 `false` 保留轮转进度（切库由
    /// 新库实例天然重置）。不支持游标的后端默认复用 [`Backend::clip_images_page`]。
    fn clip_images_page_with_reset(
        &self,
        offset: usize,
        limit: usize,
        reset_unreadable_retry_cursor: bool,
    ) -> Result<ClipImagePage> {
        let _ = reset_unreadable_retry_cursor;
        self.clip_images_page(offset, limit)
    }
    /// 剪藏配图目录后台增量加载一步（最多处理 `limit` 篇尚未入派生索引的文章）。
    fn clip_images_backfill_step(&self, limit: usize) -> Result<ClipImageBackfill> {
        let _ = limit;
        Ok(ClipImageBackfill::default())
    }
    /// 主动重试派生目录中读取失败的文章配图槽位（有界，只读最多 `limit` 篇失败文章）。
    fn clip_images_retry_unreadable_step(&self, limit: usize) -> Result<ClipImageBackfill> {
        let _ = limit;
        Ok(ClipImageBackfill::default())
    }
    /// 秒存视频剪藏：只写封面与元数据，绝不触发视频下载。
    /// 同来源 URL 已有视频条目时不重复入库，返回其 ID（`duplicate = true`）。
    #[cfg(not(target_family = "wasm"))]
    fn save_video_clipping(
        &self,
        request: &crate::video::VideoClippingRequest,
    ) -> std::result::Result<crate::video::VideoIntakeOutcome, crate::video::VideoError> {
        let _ = request;
        Err(crate::video::VideoError::Unsupported(
            "当前后端不支持视频剪藏".to_string(),
        ))
    }
    /// 手动下载单条视频（需要已安装引擎），完成后原地升级为可离线播放。
    #[cfg(not(target_family = "wasm"))]
    fn download_video(
        &self,
        id: &ItemId,
        tools: &crate::video::VideoToolset,
        options: &crate::video::VideoDownloadOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::video::VideoDownloadEvent),
    ) -> std::result::Result<crate::video::VideoDownloadSummary, crate::video::VideoError> {
        let _ = (id, tools, options, cancel, progress);
        Err(crate::video::VideoError::Unsupported(
            "当前后端不支持视频下载".to_string(),
        ))
    }
    /// 按条目内视频 ID 下载（多视频条目）；默认后端不支持，由核心库实现。
    #[cfg(not(target_family = "wasm"))]
    fn download_video_at(
        &self,
        id: &ItemId,
        video_id: &str,
        tools: &crate::video::VideoToolset,
        options: &crate::video::VideoDownloadOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::video::VideoDownloadEvent),
    ) -> std::result::Result<crate::video::VideoDownloadSummary, crate::video::VideoError> {
        let _ = (id, video_id, tools, options, cancel, progress);
        Err(crate::video::VideoError::Unsupported(
            "当前后端不支持视频下载".to_string(),
        ))
    }
    /// 读取视频剪藏的可播放状态所需信息（长度 / 尺寸 / 已下载字节）。
    #[cfg(not(target_family = "wasm"))]
    fn video_state(&self, id: &ItemId) -> Result<crate::video::VideoState> {
        let _ = id;
        Err(CoreError::Unsupported("当前后端不支持视频".to_string()))
    }
    /// 删除已下载的本地视频文件但保留封面、正文与来源链接，返回释放字节数与实际被删槽位。
    /// `video_id` 为 `None` 或空串时默认删除首条已下载视频（兼容单槽 `v0`）。
    #[cfg(not(target_family = "wasm"))]
    fn delete_video_file(
        &self,
        id: &ItemId,
        video_id: Option<&str>,
    ) -> Result<crate::video::DeletedVideoFile> {
        let _ = (id, video_id);
        Err(CoreError::Unsupported("当前后端不支持视频清理".to_string()))
    }
    /// 清理指定条目在中断下载后残留的 `.video-dl/`、`.download.lock` 与 `.part` 临时文件。
    #[cfg(not(target_family = "wasm"))]
    fn cleanup_video_partials(&self, ids: &[ItemId]) -> usize {
        let _ = ids;
        0
    }
    /// 读取文章正文路径与纯文本。
    fn article(&self, id: &ItemId) -> Result<ArticleDoc>;
    /// 读取文章公开脱敏 Markdown（桌面阅读器/复制/弹窗展示用，不写回旧本地文件）。
    fn article_markdown(&self, id: &ItemId) -> Result<String> {
        Ok(self.article(id)?.text)
    }
    /// 一次读取阅读器所需的公开投影正文与快照（默认复用 `article`/`article_markdown`）。
    fn article_reading(&self, id: &ItemId) -> Result<ArticleReading> {
        let doc = self.article(id)?;
        if let Some(reason) = doc.quarantine {
            return Ok(ArticleReading {
                markdown: None,
                snapshot: None,
                snapshot_available: false,
                quarantine: Some(reason),
            });
        }
        let markdown = self.article_markdown(id)?;
        let snapshot_available = doc.html_path.is_some();
        Ok(ArticleReading {
            markdown: Some(markdown),
            snapshot: doc.html_path,
            snapshot_available,
            quarantine: None,
        })
    }
    /// 按需校验并返回文章快照公开路径（默认复用 `article` 的同步隔离校验）。
    fn article_snapshot(&self, id: &ItemId) -> Result<ArticleSnapshot> {
        let doc = self.article(id)?;
        if let Some(reason) = doc.quarantine {
            return Ok(ArticleSnapshot {
                snapshot: None,
                quarantine: Some(reason),
            });
        }
        Ok(ArticleSnapshot {
            snapshot: doc.html_path,
            quarantine: None,
        })
    }
    /// 导出 Quiet DocxXML 与资源清单。
    fn export_quiet(&self, id: &ItemId) -> Result<QuietExport>;
    /// 构造供 `quiet` CLI 导入的 Markdown 与本地资源清单（支持文章与单图，可选附带高亮批注）。
    /// 生成带原位 4 色高亮的 DocxXML；`include_highlights=false` 时不落任何高亮。
    fn export_quiet_docxml(
        &self,
        id: &ItemId,
        include_highlights: bool,
    ) -> Result<QuietExport> {
        let _ = include_highlights;
        self.export_quiet(id)
    }
    /// 构造供 `quiet` CLI 导入的 Markdown 与本地资源清单（支持文章与单图，可选附带高亮批注）。
    fn export_quiet_markdown(
        &self,
        id: &ItemId,
        include_highlights: bool,
    ) -> Result<QuietMarkdownExport> {
        let _ = (id, include_highlights);
        Err(CoreError::Unsupported("当前后端不支持 Quiet Markdown 导出".to_string()))
    }
    /// 读取本地译文缓存记录（键：`clip_id` / `content_hash` / `target_lang` / `engine_key`）。
    fn translation_load(
        &self,
        key: &crate::translate::TranslationKey,
    ) -> Result<Vec<crate::translate::TranslationRecord>> {
        let _ = key;
        Ok(Vec::new())
    }
    /// 写入本地译文缓存记录（按主键 upsert）。
    fn translation_save(
        &self,
        key: &crate::translate::TranslationKey,
        rows: &[crate::translate::TranslationRecord],
    ) -> Result<()> {
        let _ = (key, rows);
        Ok(())
    }
    /// 全部剪藏的已缓存译题（`clip_id -> 译题`，按目标语言与当前引擎）。
    fn translation_titles(
        &self,
        target_lang: &str,
        engine_key: &str,
    ) -> Result<std::collections::HashMap<ItemId, String>> {
        let _ = (target_lang, engine_key);
        Ok(std::collections::HashMap::new())
    }
    /// 本地译文缓存占用字节数（只读统计，不删除任何数据）。
    fn translation_cache_usage(&self) -> Result<u64> {
        Ok(0)
    }
    /// 清理本地译文缓存（只清独立译文表，绝不触碰原文件与条目；不是整目录 `clear_cache`）。
    fn translation_cache_clear(&self) -> Result<u64> {
        Ok(0)
    }
    /// 读取文章导出用 Markdown；`bilingual=true` 且存在本地译文时附带双语段落，否则原样返回。
    fn article_markdown_for_export(
        &self,
        id: &ItemId,
        bilingual: bool,
        target_lang: &str,
    ) -> Result<Option<String>> {
        let _ = (id, bilingual, target_lang);
        Ok(None)
    }
    /// 构造 Quiet DocxXML，可选把本地已缓存译文作为双语段落带出。
    fn export_quiet_docxml_bilingual(
        &self,
        id: &ItemId,
        include_highlights: bool,
        target_lang: &str,
    ) -> Result<QuietExport> {
        let _ = target_lang;
        self.export_quiet_docxml(id, include_highlights)
    }
    /// 构造 Quiet Markdown 导出，可选把本地已缓存译文作为双语段落带出。
    fn export_quiet_markdown_bilingual(
        &self,
        id: &ItemId,
        include_highlights: bool,
        target_lang: &str,
    ) -> Result<QuietMarkdownExport> {
        let _ = target_lang;
        self.export_quiet_markdown(id, include_highlights)
    }
    /// 构造 Quiet DocxXML（含高亮），可选附带双语译文。
    fn export_quiet_bilingual(&self, id: &ItemId, target_lang: &str) -> Result<QuietExport> {
        let _ = target_lang;
        self.export_quiet(id)
    }
    /// 按来源 URL 查找是否已保存（供浏览器扩展去重提示）。
    fn find_by_source_url(&self, url: &str) -> Result<Option<ItemId>> {
        let _ = url;
        Ok(None)
    }

    /// 建立/替换与 Quiet 文档的关联（只有文章条目允许）。
    fn quiet_link(&self, id: &ItemId, doc: QuietDoc) -> Result<Item> {
        let _ = (id, doc);
        Err(CoreError::Unsupported("当前后端不支持 Quiet 关联".to_string()))
    }
    /// 解除与 Quiet 文档的关联；已保存的版本文件保留。
    fn quiet_unlink(&self, id: &ItemId) -> Result<Item> {
        let _ = id;
        Err(CoreError::Unsupported("当前后端不支持 Quiet 关联".to_string()))
    }
    /// 全部已关联且未删除的条目，供启动扫描。
    fn quiet_linked(&self) -> Result<Vec<QuietLinkedItem>> {
        Ok(Vec::new())
    }
    /// 批注推送结果回写：已同步 ID、Quiet 批注线程映射、待推队列与 rev 指针。
    fn quiet_note_result(&self, id: &ItemId, report: QuietNoteReport) -> Result<()> {
        let _ = (id, report);
        Err(CoreError::Unsupported("当前后端不支持 Quiet 同步".to_string()))
    }
    /// 在条目目录 `versions/` 保存一份 Quiet 正文快照；`advance_pointer`
    /// 为 true 时同时推进同步指针（导入时），false 时只存档（远端改动检测）。
    fn quiet_save_version(
        &self,
        id: &ItemId,
        rev: &str,
        doc_path: &str,
        synced_at: i64,
        content: &str,
        advance_pointer: bool,
    ) -> Result<QuietVersion> {
        let _ = (id, rev, doc_path, synced_at, content, advance_pointer);
        Err(CoreError::Unsupported("当前后端不支持 Quiet 版本".to_string()))
    }
    /// 标记 Quiet 侧有新版本待应用到正文（不移动正文基线 `last_rev`）。
    fn quiet_mark_remote(&self, id: &ItemId, rev: &str) -> Result<Item> {
        let _ = (id, rev);
        Err(CoreError::Unsupported("当前后端不支持 Quiet 同步".to_string()))
    }
    /// 手动同步确认「已是最新」：刷新 `last_synced_at` 并清掉待应用标记。
    fn quiet_mark_synced(&self, id: &ItemId, rev: &str) -> Result<Item> {
        let _ = (id, rev);
        Err(CoreError::Unsupported("当前后端不支持 Quiet 同步".to_string()))
    }
    /// 把 Quiet 最新正文写回 `files/content.md`：旧正文先备份到 `versions/`，
    /// 按 quote 尽力重锚既有高亮，并刷新全文索引与同步指针。
    fn quiet_apply_remote(
        &self,
        id: &ItemId,
        markdown: &str,
        rev: &str,
        synced_at: i64,
    ) -> Result<QuietApplyOutcome> {
        let _ = (id, markdown, rev, synced_at);
        Err(CoreError::Unsupported("当前后端不支持 Quiet 同步".to_string()))
    }
    /// 版本列表，按时间倒序。
    fn quiet_versions(&self, id: &ItemId) -> Result<Vec<QuietVersion>> {
        let _ = id;
        Ok(Vec::new())
    }
    /// 读取一个版本文件的全文。
    fn quiet_version_read(&self, id: &ItemId, file: &str) -> Result<String> {
        let _ = (id, file);
        Err(CoreError::Unsupported("当前后端不支持 Quiet 版本".to_string()))
    }

    /// 更新单条。
    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item>;
    /// 批量更新。
    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()>;

    /// 逐项写入评分并返回每项结果；单项失败不影响其它项。
    ///
    /// 失败项会尽量回读当前真实条目，供界面撤销乐观值并展示真实评分。
    fn set_rating_reported(&self, ids: &[ItemId], rating: u8) -> Vec<RatingPatchOutcome> {
        let patch = Patch {
            rating: Some(rating),
            ..Default::default()
        };
        ids.iter()
            .map(|id| match self.patch(id, &patch) {
                Ok(item) => RatingPatchOutcome {
                    id: id.clone(),
                    item: Some(item),
                    error: None,
                },
                Err(error) => RatingPatchOutcome {
                    id: id.clone(),
                    item: self.item(id).ok(),
                    error: Some(error.to_string()),
                },
            })
            .collect()
    }

    /// 移入回收站。
    fn trash(&self, ids: &[ItemId]) -> Result<()>;
    /// 移入回收站并回报逐项结果（部分失败不丢弃已完成项）。
    fn trash_outcome(&self, ids: &[ItemId]) -> Result<ItemOpOutcome> {
        self.trash(ids).map(|_| ItemOpOutcome {
            succeeded: ids.to_vec(),
            ..Default::default()
        })
    }
    /// 从回收站恢复。
    fn restore(&self, ids: &[ItemId]) -> Result<()>;
    /// 从回收站恢复并回报逐项结果（部分失败不丢弃已完成项）。
    fn restore_outcome(&self, ids: &[ItemId]) -> Result<ItemOpOutcome> {
        self.restore(ids).map(|_| ItemOpOutcome {
            succeeded: ids.to_vec(),
            ..Default::default()
        })
    }
    /// 彻底删除指定条目（仅允许删除已在回收站中的条目），返回删除条目数。
    fn purge(&self, ids: &[ItemId]) -> Result<usize>;
    /// 不受当前空间、分页和筛选影响。
    fn trash_snapshot(&self) -> Result<TrashSnapshot> {
        Err(CoreError::Unsupported("回收站清单".into()))
    }
    /// 同一写锁内复核清单并删除。清单变化时返回 None，调用方必须重新确认。
    fn purge_confirmed(&self, _expected: &TrashSnapshot) -> Result<Option<DeleteOutcome>> {
        Err(CoreError::Unsupported("按清单清空".into()))
    }
    /// 清空回收站，返回实际删除的条目 ID（供界面只裁剪真正失效的撤销记录）。
    fn empty_trash(&self) -> Result<Vec<ItemId>>;
    /// 彻底删除并回报真实已删 ID 与失败信息（部分失败不丢弃已完成项）。
    fn purge_outcome(&self, ids: &[ItemId]) -> Result<DeleteOutcome> {
        self.purge(ids).map(|count| DeleteOutcome {
            deleted: ids.iter().take(count).cloned().collect(),
            failed: 0,
            error: None,
        })
    }
    /// 清空回收站并回报真实已删 ID 与失败信息（部分失败不丢弃已完成项）。
    fn empty_trash_outcome(&self) -> Result<DeleteOutcome> {
        self.empty_trash().map(|deleted| DeleteOutcome {
            deleted,
            failed: 0,
            error: None,
        })
    }

    /// 标签及数量。
    fn tags(&self) -> Result<Vec<TagCount>>;
    /// 按空间范围过滤的标签及数量。
    fn tags_for(&self, scope: Option<ScopeFilter>) -> Result<Vec<TagCount>> {
        let _ = scope;
        self.tags()
    }
    /// 新建标签（归属指定空间，支持先建空标签再拖拽或挑选打标）。
    fn create_tag(&self, name: &str, scope: ScopeFilter) -> Result<String> {
        let _ = (name, scope);
        Err(CoreError::Unsupported("当前后端不支持手动新建标签".to_string()))
    }
    /// 删除标签（从指定空间及其条目中移除）。
    fn delete_tag(&self, name: &str, scope: ScopeFilter) -> Result<()> {
        let _ = (name, scope);
        Err(CoreError::Unsupported("当前后端不支持删除标签".to_string()))
    }
    /// 文件夹扁平列表。
    fn folders(&self) -> Result<Vec<Folder>>;
    /// 按空间范围过滤的文件夹及条目计数。
    fn folders_for(&self, scope: Option<ScopeFilter>) -> Result<Vec<Folder>> {
        let _ = scope;
        self.folders()
    }
    /// 新建文件夹（默认归属图库空间）。
    fn create_folder(&self, name: &str, parent: Option<&FolderId>) -> Result<Folder>;
    /// 在指定空间内新建文件夹（若指定父文件夹则自动继承父文件夹空间）。
    fn create_folder_in(
        &self,
        name: &str,
        parent: Option<&FolderId>,
        scope: ScopeFilter,
    ) -> Result<Folder> {
        let _ = scope;
        self.create_folder(name, parent)
    }
    /// 重命名文件夹。
    fn rename_folder(&self, id: &FolderId, name: &str) -> Result<Folder>;
    /// 设置文件夹图标颜色：`None` 恢复默认中性灰，只接受 `#RRGGBB`。
    fn set_folder_color(&self, id: &FolderId, color: Option<&str>) -> Result<Folder>;
    /// 设置文件夹图标与颜色（`None` 恢复默认文件夹图标/默认中性灰）；
    /// 图标只接受内置线性图标或单个合法 Emoji。
    fn set_folder_style(
        &self,
        id: &FolderId,
        icon: Option<&crate::icon_style::IconSpec>,
        color: Option<&str>,
    ) -> Result<Folder> {
        let _ = icon;
        self.set_folder_color(id, color)
    }
    /// 设置标签图标与颜色（`None` 恢复默认 `#` 与默认中性灰）；
    /// 图标只接受内置线性图标或单个合法 Emoji。
    fn set_tag_style(
        &self,
        name: &str,
        scope: ScopeFilter,
        icon: Option<&crate::icon_style::IconSpec>,
        color: Option<&str>,
    ) -> Result<()> {
        let _ = (name, scope, icon, color);
        Err(CoreError::Unsupported(
            "当前后端不支持自定义标签图标".to_string(),
        ))
    }
    /// 只删文件夹，不删图。
    fn delete_folder(&self, id: &FolderId) -> Result<()>;
    /// 在写锁内原子校验文件夹为空且无子目录后再删除（用于撤回新建文件夹，防止竞态误删）。
    fn delete_empty_folder(&self, id: &FolderId) -> Result<()> {
        let all = self.folders()?;
        let target = all
            .iter()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(format!("文件夹 {id}")))?;
        if target.item_count > 0 || all.iter().any(|f| f.parent.as_ref() == Some(id)) {
            return Err(CoreError::Unsupported(
                "文件夹已有内容或子目录，无法撤回创建".to_string(),
            ));
        }
        self.delete_folder(id)
    }
    /// 移动文件夹。
    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder>;

    /// 返回缩略图缓存文件路径，必要时同步生成；同一张图并发调用串行化。
    fn thumbnail(&self, id: &ItemId, px: u32) -> Result<PathBuf>;
    /// 文章卡片封面：文章条目带封面且 `px` 为列表槽位 512 时，从预览源原件先居中裁
    /// 2.5:1 横幅再按卡片显示宽度缩放并写入独立缓存；其它条目与尺寸回退普通缩略图。
    fn card_cover(&self, id: &ItemId, px: u32) -> Result<PathBuf> {
        self.thumbnail(id, px)
    }
    /// Quiet 图库图片的缩略图：库外任意本地图片，缓存键按路径，mtime 变化自动失效。
    fn quiet_thumbnail(&self, source: &std::path::Path, px: u32) -> Result<PathBuf> {
        let _ = (source, px);
        Err(CoreError::Unsupported(
            "当前后端不支持 Quiet 图库缩略图".to_string(),
        ))
    }
    /// 返回库内原图绝对路径（用于复制原图、Finder 显示、导出与高清预览）。
    fn original_path(&self, id: &ItemId) -> Result<PathBuf>;
    /// 灯箱/快看展示路径：有条目派生 PNG 时优先返回它，否则回退原图。
    /// 与 `original_path` 区分：复制、导出、外部打开始终拿原文件。
    fn preview_path(&self, id: &ItemId) -> Result<PathBuf> {
        self.original_path(id)
    }

    /// 库目录被外部改动后重建索引；启动时索引缺失也会调用。
    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()>;

    /// 读取本地云同步状态；未启用、只读库、演示或 wasm 后端安全返回禁用状态。
    fn cloud_sync_status(&self) -> Result<CloudSyncStatus> {
        Ok(CloudSyncStatus::default())
    }

    /// 只读云同步连接检查：不写远端、不改本地图库或自动同步开关。
    fn cloud_sync_test(&self, _target: &CloudSyncTarget) -> Result<()> {
        Err(CoreError::Unsupported("当前后端不支持云同步连接测试".to_string()))
    }

    /// 仅读远端库头和设备进度，判断是否有其他设备发布的新批次。
    fn cloud_sync_probe(
        &self,
        _target: &CloudSyncTarget,
        _cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<bool> {
        Ok(false)
    }

    /// 执行云同步动作（创建/加入/立即同步/重试隔离项）。
    ///
    /// `cancel` 置位后应尽快停止后续远端写入；旧任务结果不得写入新图库。
    fn cloud_sync_run(
        &self,
        _target: &CloudSyncTarget,
        _action: CloudSyncAction,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(CloudSyncProgress),
    ) -> Result<CloudSyncSummary> {
        Err(CoreError::Unsupported("当前后端不支持云同步".to_string()))
    }

    /// 与 [`Backend::cloud_sync_run`] 相同，但在加入云端图库（含空库加入/只下载）前
    /// 可按已确认的图库 ID 校验远端库头；`None` 保持旧调用不额外校验的语义。
    fn cloud_sync_run_expected_library(
        &self,
        target: &CloudSyncTarget,
        action: CloudSyncAction,
        expected_library_id: Option<&str>,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(CloudSyncProgress),
    ) -> Result<CloudSyncSummary> {
        let _ = expected_library_id;
        self.cloud_sync_run(target, action, cancel, progress)
    }

    /// 读取本地冲突原稿列表（只读，不连网）；只读/演示/wasm 安全返回空。
    fn cloud_sync_conflicts(&self) -> Result<Vec<CloudSyncConflict>> {
        Ok(Vec::new())
    }

    /// 采用某个冲突原稿标题，清除标题冲突并记录为新的本地变更。
    fn cloud_sync_resolve_title(&self, _item_id: &ItemId, _title: &str) -> Result<Item> {
        Err(CoreError::Unsupported("当前后端不支持处理云同步冲突".to_string()))
    }

    /// 只读检查远端目标目录与库头（不创建目录、不写远端）。
    fn cloud_sync_inspect(&self, _target: &CloudSyncTarget) -> Result<CloudSyncTargetInspection> {
        Err(CoreError::Unsupported("当前后端不支持检查云端图库".to_string()))
    }

    /// 只读列出服务地址/所选存储桶（或明确范围 `scope`）下一层的可用云端图库。
    /// 不递归、不写远端；结果受请求数与分页上限约束，`truncated` 表示未列全。
    fn cloud_sync_list_libraries(
        &self,
        _target: &CloudSyncTarget,
        _scope: &str,
        _cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<CloudSyncLibraryList> {
        Err(CoreError::Unsupported(
            "当前后端不支持列出云端图库".to_string(),
        ))
    }

    /// 读取当前本机图库的条目与配置摘要（只读）。
    fn cloud_sync_local_summary(&self) -> Result<CloudSyncLocalSummary> {
        Ok(CloudSyncLocalSummary::default())
    }

    /// 读取有限条待上传/被隔离条目（不扫全库、不联网、不含凭据或绝对路径）。
    fn cloud_sync_pending_items(&self, _limit: usize) -> Result<CloudSyncPendingList> {
        Ok(CloudSyncPendingList::default())
    }

    /// 非空库合并第一步：在 `dest_root` 新建空合并库，只读加入并下载云端，
    /// 读取本机原库生成合并计划；不写云端、不改原库、不导入本机条目。
    fn cloud_sync_merge_preview(
        &self,
        _target: &CloudSyncTarget,
        _dest_root: &std::path::Path,
        _dest_name: &str,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergePreview> {
        Err(CoreError::Unsupported("当前后端不支持合并到云端图库".to_string()))
    }

    /// 与 [`Backend::cloud_sync_merge_preview`] 相同，但在读取云端库头后、暂存库采用
    /// 远端身份与下载前校验已确认的图库 ID；`None` 保持旧调用语义。
    fn cloud_sync_merge_preview_expected_library(
        &self,
        target: &CloudSyncTarget,
        dest_root: &std::path::Path,
        dest_name: &str,
        expected_library_id: Option<&str>,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergePreview> {
        let _ = expected_library_id;
        self.cloud_sync_merge_preview(target, dest_root, dest_name, cancel, progress)
    }

    /// 非空库合并第二步：把本机原库内容安全导入已下载云端的合并库；
    /// 仍不写云端，准备完成后等待用户再次选择同步方式。
    fn cloud_sync_merge_apply(
        &self,
        _dest_root: &std::path::Path,
        _cancel: &std::sync::atomic::AtomicBool,
        _progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergeResult> {
        Err(CoreError::Unsupported("当前后端不支持合并到云端图库".to_string()))
    }
}

/// 归一化单个标签名：去空白、去前导 `#`、转小写；空名返回 `None`。
///
/// 主库标签操作、外部文件夹标签存储与跨端界面共用这一份纯函数（网页演示 wasm 可用），
/// 不再另写 trim / `#` / 大小写 / 空值规则。
pub fn normalize_tag_name(raw: &str) -> Option<String> {
    let normalized = raw.trim().trim_start_matches('#').trim().to_lowercase();
    (!normalized.is_empty()).then_some(normalized)
}

/// 归一文件夹图标颜色：`None` 恢复默认；`Some` 必须是 `#RRGGBB`，统一存大写。
pub fn normalize_folder_color(color: Option<&str>) -> Result<Option<String>> {
    normalize_style_color(color, "文件夹颜色")
}

/// 归一标签图标颜色：`None` 恢复默认；`Some` 必须是 `#RRGGBB`，统一存大写。
pub fn normalize_tag_color(color: Option<&str>) -> Result<Option<String>> {
    normalize_style_color(color, "标签颜色")
}

fn normalize_style_color(color: Option<&str>, label: &str) -> Result<Option<String>> {
    let Some(color) = color else {
        return Ok(None);
    };
    crate::icon_style::normalized_hex_color(color)
        .map(Some)
        .ok_or_else(|| {
            CoreError::Unsupported(format!("{label}必须是 #RRGGBB：{}", color.trim()))
        })
}
