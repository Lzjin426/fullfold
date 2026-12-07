//! `docs/CORE-API.md` 与 `docs/CONTRACT-v4.md` 第 2 节的冻结接口。
//!
//! 本文件只声明契约，不含实现；签名与文档保持一致，改动需主控同意。

use std::path::{Path, PathBuf};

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
    /// 本地视频；网格与缩略图使用封面帧 `files/poster.jpg`。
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
    /// 图库：全部图片与视频素材（`kind` 为 `Image` 或 `Video`）。
    #[default]
    Gallery,
    /// 网页剪藏：全部网页文章（`kind == Article`）。
    Clips,
}

/// 文章内的一条划词高亮与批注。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Highlight {
    /// 高亮唯一 ID，形如 `hl_...`。
    pub id: String,
    /// Markdown 源码中的起始 UTF-8 字节偏移。
    pub start: usize,
    /// Markdown 源码中的结束 UTF-8 字节偏移。
    pub end: usize,
    /// 选中时的原文快照，用于定位兜底与标注列表展示。
    pub quote: String,
    /// 颜色名称：`yellow` | `green` | `blue` | `pink`。
    #[serde(default = "default_highlight_color")]
    pub color: String,
    /// 可选批注文字。
    #[serde(default)]
    pub note: String,
    /// 创建时间，unix 毫秒。
    #[serde(default)]
    pub created_at: i64,
}

fn default_highlight_color() -> String {
    "yellow".to_string()
}

/// 往文章正文插入内容的位置。偏移均为 `content.md` 的 UTF-8 字节偏移。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertPosition {
    /// 插到包含该偏移的 Markdown 块之前（通常传选区起点）。
    Before(usize),
    /// 插到包含该偏移的 Markdown 块之后（通常传选区终点）。
    After(usize),
    /// 追加到文末。
    End,
}

/// 往文章正文插入的内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertContent {
    /// 一段原样 Markdown 文字，作为独立段落插入，不做转义。
    Text(String),
    /// 图库里的图片或视频条目；文件会复制进文章目录，不引用原件。
    GalleryItem(ItemId),
    /// 图片字节（例如剪贴板图片），统一存为 PNG。
    ImageBytes(Vec<u8>),
}

/// 插入内容的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InsertKind {
    /// 文字。
    Text,
    /// 图片。
    Image,
    /// 视频。
    Video,
}

/// 文章里一条「插入」记录，供标注栏列出与删除。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArticleInsert {
    /// 记录唯一 ID，形如 `ins_...`。
    pub id: String,
    /// 内容类型。
    pub kind: InsertKind,
    /// 插入正文的原始 Markdown 块（不含前后分隔空行）。
    pub markdown: String,
    /// 素材文件相对条目目录的路径，例如 `files/inline/1a2b3c4d.png`；文字为 `None`。
    #[serde(default)]
    pub file: Option<String>,
    /// 块在 `content.md` 里的起始字节偏移，仅作删除时的定位提示；正文有同样的块时据此挑最近的一处。
    #[serde(default)]
    pub offset: usize,
    /// 创建时间，unix 毫秒。
    #[serde(default)]
    pub created_at: i64,
    /// 素材文件是否由插入新建（插入前目录里没有同名文件）。只有为 true 的记录删除时才可能删文件，
    /// 避免误删剪藏时已有、只被 `snapshot.html` 等引用的原有素材；旧记录缺该字段时按 false 处理。
    #[serde(default)]
    pub owned: bool,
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
}

/// 核心库统一返回类型。
pub type Result<T> = std::result::Result<T, CoreError>;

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

#[derive(Debug, Clone)]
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
    /// 视频时长，毫秒；图片与文章为 0。
    pub duration_ms: u64,
    /// 是否已读。
    pub read: bool,
    /// 划词高亮条数。
    pub highlight_count: usize,
    /// 文章是否有本地封面图。
    pub has_cover: bool,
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
    /// 导入来源链接。
    pub source_url: Option<String>,
    /// 文章作者。
    pub author: Option<String>,
    /// 文章发布时间，原样保存。
    pub published_at: Option<String>,
    /// 文章摘要。
    pub excerpt: Option<String>,
    /// 预计阅读分钟数；图片为 0。
    pub reading_min: u32,
    /// 视频时长，毫秒；图片与文章为 0。
    pub duration_ms: u64,
    /// 文章封面相对路径，例如 `files/cover.jpg`。
    pub cover: Option<String>,
    /// 是否已读。
    pub read: bool,
    /// 阅读进度（0.0–1.0）。
    pub read_progress: f32,
    /// 划词高亮与批注列表。
    pub highlights: Vec<Highlight>,
    /// 下载失败未本地化的远程图片 URL 列表。
    pub failed_images: Vec<String>,
    /// 用户往文章正文插入的内容记录；非文章为空。
    pub inserts: Vec<ArticleInsert>,
    /// 进回收站的时间，unix 毫秒；未删除为 `None`。
    pub deleted_at: Option<i64>,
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
    /// `#RRGGBB`，与色板中任一色接近即命中。
    pub colors: Vec<String>,
    /// 小写、不带点的扩展名。
    pub exts: Vec<String>,
    /// 空间范围过滤（图库 vs 网页剪藏）；`None` 表示全部。
    pub scope: Option<ScopeFilter>,
    /// 按内容类型过滤（图片 / 文章 / 视频）；`None` 表示全部。
    pub kind: Option<ItemKind>,
    /// 只看未读。
    pub unread: bool,
    /// 只看含划词高亮的条目。
    pub has_highlights: bool,
    /// `true` 只看回收站。
    pub trashed: bool,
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

#[derive(Debug, Clone)]
/// 一页查询结果。
pub struct Page {
    /// 本页条目。
    pub items: Vec<ItemSummary>,
    /// 满足条件的总数，不等同本页数量。
    pub total: usize,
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
    /// `cover` 或 `inline`。
    pub role: String,
    /// 可选：浏览器扩展已抓取的图片字节（Base64 或 data URL），存在时跳过桌面端公网下载。
    pub data_base64: Option<String>,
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

/// 浏览器捕获载荷，字段与本地桥 JSON 一致。
#[derive(Debug, Clone, Default)]
pub struct CapturePayload {
    /// 捕获类型。
    pub kind: CaptureKind,
    /// 来源页面信息。
    pub source: CaptureSource,
    /// 图片列表。
    pub images: Vec<CaptureImage>,
    /// 文章正文；图片捕获时为 `None`。
    pub article: Option<CaptureArticle>,
    /// 可选：剪藏时顺手打上的标签。
    pub tags: Vec<String>,
    /// 可选：剪藏时顺手归入的文件夹 ID。
    pub folders: Vec<FolderId>,
    /// 可选：剪藏时顺手写的备注。
    pub note: String,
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
}

/// 浏览器扩展上传的网页视频的元数据（视频字节本身已由本地桥写入临时文件）。
#[derive(Debug, Clone, Default)]
pub struct CaptureVideoMeta {
    /// 视频所在页面 URL，落库为 `source_url`。
    pub page_url: String,
    /// 页面标题，落库为条目标题；为空时用视频文件名。
    pub page_title: String,
    /// 视频文件本身的 URL，用于推断扩展名与兜底标题。
    pub video_url: String,
    /// 上传请求的 `Content-Type`，用于推断扩展名。
    pub content_type: String,
    /// 可选：剪藏时顺手打上的标签。
    pub tags: Vec<String>,
    /// 可选：剪藏时顺手归入的文件夹 ID。
    pub folders: Vec<FolderId>,
    /// 可选：剪藏时顺手写的备注。
    pub note: String,
    /// 可选：要附加到的文章条目 ID；有值时视频存进该文章而不是新建视频条目。
    pub attach_to: Option<ItemId>,
    /// 可选：文章正文里第几个视频占位（从 0 起）；为空或找不到时追加到文末。
    pub slot: Option<u32>,
    /// 可选：附加进文章时显示的视频名（原文件名）。
    pub name: String,
}

/// 文章文档路径与纯文本。
#[derive(Debug, Clone)]
pub struct ArticleDoc {
    /// `files/content.md` 绝对路径。
    pub markdown_path: PathBuf,
    /// `files/snapshot.html` 绝对路径。
    pub html_path: PathBuf,
    /// 从 Markdown 提取的纯文本。
    pub text: String,
}

/// Quiet 导出结果；XML 为 DocxXML 片段。
#[derive(Debug, Clone)]
pub struct QuietExport {
    /// DocxXML 字符串。
    pub xml: String,
    /// 需要复制到 Quiet 库 `.assets/` 的本地文件。
    pub assets: Vec<PathBuf>,
}

/// 面向 `quiet` CLI 导入的 Markdown 打包结果（支持文章与图片）。
#[derive(Debug, Clone)]
pub struct QuietMarkdownExport {
    /// 建议文档标题。
    pub title: String,
    /// Markdown 正文（本地图片使用相对文件名引用）。
    pub markdown: String,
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
    /// 来源链接（空串表示清空）。
    pub source_url: Option<String>,
    /// 已读状态。
    pub read: Option<bool>,
    /// 阅读进度（0.0–1.0）。
    pub read_progress: Option<f32>,
    /// 整体替换划词高亮列表。
    pub highlights: Option<Vec<Highlight>>,
}

/// Fullfold核心库接口；所有方法均为阻塞调用。
pub trait Backend {
    /// 图库基本信息。
    fn info(&self) -> LibraryInfo;
    /// 侧栏计数。
    fn counts(&self) -> Result<Counts>;
    /// 按空间范围过滤的侧栏计数。
    fn counts_for(&self, scope: Option<ScopeFilter>) -> Result<Counts> {
        let _ = scope;
        self.counts()
    }

    /// 分页查询。
    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page>;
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

    /// 保存浏览器捕获的图片或文章；逐图下载失败只记入报告，不中断整单。
    fn save_capture(
        &self,
        payload: &CapturePayload,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport>;
    /// 保存浏览器扩展上传的网页视频。
    ///
    /// `temp_path` 是本地桥写好的临时文件（应位于库的 staging 目录，保证可 rename）；
    /// 无论成功、重复还是失败，返回后该临时文件都不会残留。
    /// 不是可识别的视频（如下载到错误页）或当前平台不支持时返回 `CoreError::Unsupported`。
    fn save_captured_video(
        &self,
        meta: &CaptureVideoMeta,
        temp_path: &Path,
    ) -> Result<CaptureReport>;
    /// 把浏览器扩展上传的网页视频附加进已保存的文章条目。
    ///
    /// 视频存为文章目录下的 `files/video/<sha8>.<ext>`，并把正文第 `slot` 个视频占位行
    /// 换成 `[▶ name](files/video/<sha8>.<ext>)`；`slot` 为空或找不到时追加到文末。
    /// 目标不存在或不是文章时返回 `CoreError::NotFound`；不是可识别的视频时返回
    /// `CoreError::Unsupported`。无论结果如何，返回后 `temp_path` 都不会残留。
    fn attach_video_to_article(
        &self,
        article_id: &ItemId,
        slot: Option<u32>,
        name: &str,
        temp_path: &Path,
    ) -> Result<CaptureReport> {
        let _ = (article_id, slot, name);
        let _ = std::fs::remove_file(temp_path);
        Err(CoreError::Unsupported(
            "当前后端不支持把视频附加进文章".to_string(),
        ))
    }
    /// 往文章正文插入文字、图库素材或图片字节，返回更新后的条目（高亮已随插入右移）。
    ///
    /// 插入块前后各留一个空行；选区落在代码块、表格或列表里时插到整块之外。
    /// 图片存为 `files/inline/<sha8>.<ext>`，视频存为 `files/video/<sha8>.<ext>`，同内容只存一份。
    /// 目标不存在或不是文章时返回 `CoreError::NotFound`；素材既不是图片也不是视频、
    /// 或阅读器无法显示且无法转成 PNG 时返回 `CoreError::Unsupported`，正文不变。
    fn insert_into_article(
        &self,
        article_id: &ItemId,
        position: InsertPosition,
        content: InsertContent,
    ) -> Result<Item> {
        let _ = (article_id, position, content);
        Err(CoreError::Unsupported(
            "当前后端不支持往文章插入内容".to_string(),
        ))
    }
    /// 删除一条插入：按文本从正文移除该块与插入时加的分隔空行，高亮逆向回移；
    /// 素材文件仅在正文不再引用时删除。正文里已找不到该块时只删记录。
    fn remove_article_insert(&self, article_id: &ItemId, insert_id: &str) -> Result<Item> {
        let _ = (article_id, insert_id);
        Err(CoreError::Unsupported(
            "当前后端不支持删除文章插入".to_string(),
        ))
    }
    /// 读取文章正文路径与纯文本。
    fn article(&self, id: &ItemId) -> Result<ArticleDoc>;
    /// 导出 Quiet DocxXML 与资源清单。
    fn export_quiet(&self, id: &ItemId) -> Result<QuietExport>;
    /// 构造供 `quiet` CLI 导入的 Markdown 与本地资源清单（支持文章与单图，可选附带高亮批注）。
    fn export_quiet_markdown(
        &self,
        id: &ItemId,
        include_highlights: bool,
    ) -> Result<QuietMarkdownExport> {
        let _ = (id, include_highlights);
        Err(CoreError::Unsupported("当前后端不支持 Quiet Markdown 导出".to_string()))
    }
    /// 按来源 URL 查找是否已保存（供浏览器扩展去重提示）。
    fn find_by_source_url(&self, url: &str) -> Result<Option<ItemId>> {
        let _ = url;
        Ok(None)
    }

    /// 更新单条。
    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item>;
    /// 批量更新。
    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()>;

    /// 移入回收站。
    fn trash(&self, ids: &[ItemId]) -> Result<()>;
    /// 从回收站恢复。
    fn restore(&self, ids: &[ItemId]) -> Result<()>;
    /// 彻底删除指定条目（仅允许删除已在回收站中的条目），返回删除条目数。
    fn purge(&self, ids: &[ItemId]) -> Result<usize>;
    /// 清空回收站，返回删除条目数。
    fn empty_trash(&self) -> Result<usize>;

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
    /// 只删文件夹，不删图。
    fn delete_folder(&self, id: &FolderId) -> Result<()>;
    /// 移动文件夹。
    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder>;

    /// 返回缩略图缓存文件路径，必要时同步生成；同一张图并发调用串行化。
    fn thumbnail(&self, id: &ItemId, px: u32) -> Result<PathBuf>;
    /// 返回库内原图绝对路径（用于复制原图、Finder 显示、导出与高清预览）；视频返回视频文件本身。
    fn original_path(&self, id: &ItemId) -> Result<PathBuf>;

    /// 库目录被外部改动后重建索引；启动时索引缺失也会调用。
    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()>;
}
