//! 后台线程：所有 backend 调用（含库打开、原图导出、Finder 定位、系统打开）都走这里，UI 只收发消息。

use std::path::PathBuf;
#[cfg(not(target_family = "wasm"))]
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
#[cfg(not(target_family = "wasm"))]
use std::thread;

use crate::api::*;
#[cfg(not(target_family = "wasm"))]
use crate::fake::FakeBackend;
#[cfg(not(target_family = "wasm"))]
use crate::quiet_cli;
use crate::quiet_cli::{QuietFolder, QuietLibrary};

pub type SharedBackend = Arc<dyn Backend + Send + Sync>;

/// Quiet 图库一次成功扫描的结果。
pub struct QuietGalleryOutcome {
    /// 实际扫描的 Quiet 库根。
    pub root: PathBuf,
    /// 分组与未归类结果。
    pub gallery: fullfold_core::quiet_gallery::QuietGallery,
    /// 本次扫描耗时（毫秒，含遍历与增量解析）。
    pub scan_ms: u64,
    /// 是否命中了上次的索引缓存。
    pub cache_used: bool,
}

/// 每次资产落盘都取一个全局序号，同一纳秒内重复导出也不会互相覆盖。
#[cfg(not(target_family = "wasm"))]
static ASSET_SEQ: AtomicUsize = AtomicUsize::new(0);

/// 实时推送与启动扫描可能同时推同一篇文档：进程级串行化，避免同一批注被重复评论。
static QUIET_PUSH_LOCK: Mutex<()> = Mutex::new(());

pub enum Job {
    Open {
        path: PathBuf,
    },
    SetFake,
    Query {
        generation: u64,
        filter: Filter,
        sort: Sort,
    },
    Counts(Option<ScopeFilter>),
    Tags(Option<ScopeFilter>),
    Folders(Option<ScopeFilter>),
    Item {
        id: ItemId,
        want_exif: bool,
    },
    Items(Vec<ItemId>),
    Patch {
        id: ItemId,
        patch: Patch,
    },
    PatchMany {
        ids: Vec<ItemId>,
        patch: Patch,
    },
    Trash(Vec<ItemId>),
    Restore(Vec<ItemId>),
    Purge(Vec<ItemId>),
    EmptyTrash,
    CreateFolder {
        name: String,
        parent: Option<FolderId>,
        scope: ScopeFilter,
    },
    CreateTag {
        name: String,
        scope: ScopeFilter,
    },
    DeleteTag {
        name: String,
        scope: ScopeFilter,
    },
    RenameFolder {
        id: FolderId,
        name: String,
    },
    SetFolderColor {
        id: FolderId,
        color: Option<String>,
    },
    DeleteFolder(FolderId),
    MoveFolder {
        id: FolderId,
        new_parent: Option<FolderId>,
    },
    ImportInto {
        sources: Vec<ImportSource>,
        folder: Option<FolderId>,
    },
    Thumb {
        id: ItemId,
        px: u32,
    },
    OriginalForPreview(ItemId),
    CopyItems(Vec<ItemId>),
    RevealInFinder(ItemId),
    OpenExternal(ItemId),
    Export {
        ids: Vec<ItemId>,
        dest_dir: PathBuf,
    },
    /// 文章卡临时元数据：读 item.json 并定位条目目录（封面绝对路径随结果返回）。
    ArticleMeta(ItemId),
    /// 开发版测试样例：库挂载后后台补种（仅开发版构建编入）。
    #[cfg(fullfold_dev_edition)]
    SeedDevSamples { ffmpeg: Option<PathBuf> },
    /// 阅读页正文：`files/content.md` 的 Markdown 原文。
    ArticleDoc(ItemId),
    /// 三栏剪藏阅读器一次性加载完整条目、目录、正文与本地快照路径。
    ArticleFull(ItemId),
    /// 用系统默认浏览器打开指定 URL（跳回原网页）。
    OpenUrl(String),
    /// 用系统默认应用/浏览器打开指定本地文件（如离线 snapshot.html）。
    OpenPath(PathBuf),
    /// Quiet 导出（无 CLI 时的兜底）：生成 DocxXML，写入 `dest`，资源复制到同目录 `.assets/`。
    QuietExport {
        id: ItemId,
        dest: PathBuf,
    },
    /// Quiet CLI：探测 CLI 并列出所有 Quiet 库。
    QuietLoadLibraries,
    /// Quiet 图库：增量扫描指定仓库根（只读；结果按仓库 id 归属）。
    QuietGalleryScan {
        repo_id: String,
        root: PathBuf,
        cache: PathBuf,
        /// 取消标志：置 true 后扫描尽快返回 `CoreError::Canceled`。
        cancel: Arc<std::sync::atomic::AtomicBool>,
    },
    /// 在系统文件管理器中定位任意本地文件（Quiet 只读菜单用，不依赖图库条目）。
    RevealPath {
        path: PathBuf,
    },
    /// Quiet 只读菜单：把 Quiet 库内图片读入剪贴板（大文件在后台读）。
    CopyQuietImage {
        path: PathBuf,
    },
    /// Quiet 图库：为库外图片生成/取回缩略图（缓存键按路径，mtime 变化自动失效）。
    QuietThumb {
        source: PathBuf,
        px: u32,
    },
    /// Quiet CLI：列出指定库下所有多级子文件夹。
    QuietLoadFolders {
        bin: PathBuf,
        library: String,
    },
    /// Quiet CLI：在指定父目录下新建子文件夹。
    QuietCreateFolder {
        bin: PathBuf,
        library: String,
        parent_in: String,
        name: String,
    },
    /// Quiet CLI：批量导出条目为 Quiet 富文本文档（`.xml`）。
    QuietCliImport {
        bin: PathBuf,
        ids: Vec<ItemId>,
        target_in: String,
        title_override: Option<String>,
        include_highlights: bool,
        open_after: bool,
        library_root: Option<PathBuf>,
        /// 仅测试/隔离环境使用；生产必须为 None，避免 `--library` 与带库名的 target_in 冲突。
        cli_library: Option<PathBuf>,
        /// 失联后重新关联：允许覆盖旧关联指针，新建文档并重绑。
        relink: bool,
    },
    /// Quiet 启动扫描：逐个检查已关联文档，变化则存版本，并重试待推批注。
    QuietSyncScan,
    /// Quiet 实时推送：先落盘新批注，再立即尝试推到 Quiet。
    QuietPushNotes {
        id: ItemId,
        enqueue: Vec<QuietPendingComment>,
    },
    /// 在 Quiet 中打开已关联文档。
    QuietOpenDoc {
        bin: PathBuf,
        library: Option<PathBuf>,
        doc: String,
    },
    /// 解除 Quiet 关联（不动 Quiet 文档与已存版本）。
    QuietUnlink {
        id: ItemId,
    },
    /// 读取条目目录下的 Quiet 版本列表。
    QuietVersions(ItemId),
    /// 读取一个版本快照全文。
    QuietVersionRead {
        id: ItemId,
        file: String,
    },
    /// 本地桥捕获：落库（去重 + status=inbox），结果回填桥的 reply 通道。
    SaveCapture {
        payload: CapturePayload,
        reply: std::sync::mpsc::SyncSender<std::result::Result<CaptureReport, String>>,
    },
    /// 视频秒存（桥载荷）：只写封面与元数据，不触发视频下载；结果回填桥的 reply。
    SaveVideoCapture {
        request: fullfold_core::video::VideoClippingRequest,
        reply: std::sync::mpsc::SyncSender<
            std::result::Result<fullfold_core::video::VideoIntakeOutcome, String>,
        >,
    },
    /// 桌面粘贴链接：探测元数据后秒存进剪藏栏。
    VideoProbeAndSave {
        url: String,
    },
    /// 本地桥「存视频」：只做秒存（封面 + 元数据），失败仅日志。
    /// `job_id` 仅用于日志关联，桥侧不回读结果。
    VideoBridgeIntake {
        request: fullfold_bridge::VideoCaptureRequest,
        job_id: String,
    },
    /// 手动下载单条视频剪藏并原地升级为可播放；`cancel` 由界面持有用于取消。
    VideoDownload {
        id: ItemId,
        cancel: Arc<AtomicBool>,
        cookie: Option<String>,
    },
    /// 检测视频引擎（yt-dlp / ffmpeg）安装状态；进入设置页时触发一次。
    VideoEnginesStatus,
    /// 安装一个视频引擎（显式同意体积后触发，后台线程执行）。
    VideoEnginesInstall {
        tool: fullfold_core::video::EngineTool,
    },
    /// 正文副表后台回填：独立线程分批补旧条目，慢速让出，可中断可续跑。
    BodyBackfill,
    Rescan,
}

/// 阅读器视频条目的可播放状态（`ArticleFull` 附带，界面据此决定显示播放器还是下载按钮）。
#[derive(Debug, Clone)]
pub struct ReaderVideoState {
    pub ready: bool,
    pub file: Option<PathBuf>,
}

/// 设置页「视频下载引擎」单行状态。
#[derive(Debug, Clone)]
pub struct VideoEngineRow {
    pub tool: fullfold_core::video::EngineTool,
    /// 是否已安装且校验标记一致。
    pub installed: bool,
    /// 已安装的可执行文件路径。
    pub path: Option<PathBuf>,
    /// 安装包版本。
    pub version: Option<String>,
    /// 安装包体积（字节）；清单未记录时为 `None`。
    pub bytes: Option<u64>,
}

/// 设置页「视频下载引擎」整卡状态。
#[derive(Debug, Clone)]
pub struct VideoEnginesReport {
    pub dir: PathBuf,
    pub rows: Vec<VideoEngineRow>,
}

/// 粘贴入口秒存完成的提示数据。
pub struct VideoIntakeNotice {
    pub id: ItemId,
    pub title: String,
    pub duplicate: bool,
    pub expected_bytes: Option<u64>,
}

pub enum Msg {
    Opened(std::result::Result<LibraryInfo, String>),
    Query {
        generation: u64,
        page: std::result::Result<Page, String>,
    },
    Counts(std::result::Result<Counts, String>),
    Tags(std::result::Result<Vec<TagCount>, String>),
    Folders(std::result::Result<Vec<Folder>, String>),
    Item {
        id: ItemId,
        item: std::result::Result<Item, String>,
        exif: Option<std::result::Result<Exif, String>>,
    },
    Items(Vec<Item>),
    Patched {
        id: ItemId,
        result: std::result::Result<Item, String>,
    },
    OpDone {
        what: &'static str,
        result: std::result::Result<(), String>,
    },
    ImportProgress(ImportProgress),
    ImportDone(std::result::Result<ImportReport, String>),
    Thumb {
        id: ItemId,
        px: u32,
        path: std::result::Result<PathBuf, String>,
    },
    OriginalPath {
        id: ItemId,
        path: std::result::Result<PathBuf, String>,
    },
    CopyReady {
        paths: Vec<PathBuf>,
        image_bytes: Option<(Vec<u8>, String)>,
        error: Option<String>,
    },
    /// 开发版测试样例种子结果（仅开发版构建编入）。
    #[cfg(fullfold_dev_edition)]
    DevSamples(std::result::Result<fullfold_core::dev_samples::DevSeedOutcome, String>),
    /// (完整条目, 条目目录)
    ArticleMeta {
        id: ItemId,
        result: std::result::Result<(Item, Option<PathBuf>), String>,
    },
    ArticleDoc {
        id: ItemId,
        markdown: std::result::Result<String, String>,
    },
    ArticleFull {
        id: ItemId,
        item: std::result::Result<Item, String>,
        dir: Option<PathBuf>,
        markdown: Option<std::result::Result<String, String>>,
        snapshot: Option<PathBuf>,
        /// 视频条目附带可播放状态；非视频为 `None`。
        video: Option<ReaderVideoState>,
    },
    /// 写出的 xml 路径。
    QuietDone(std::result::Result<PathBuf, String>),
    QuietLibraries(std::result::Result<(PathBuf, Vec<QuietLibrary>), String>),
    /// Quiet 图库扫描结果：携带仓库 id，界面侧据此丢弃切走后返回的旧结果。
    QuietGalleryScanned {
        repo_id: String,
        result: std::result::Result<QuietGalleryOutcome, String>,
    },
    /// Quiet 图库扫描进度（后台节流后上报）。
    QuietGalleryProgress {
        repo_id: String,
        progress: fullfold_core::quiet_gallery::ScanProgress,
    },
    /// Quiet 图库扫描被取消（不落错误态，保留已有结果）。
    QuietGalleryCanceled {
        repo_id: String,
    },
    /// Quiet 图库缩略图生成结果。
    QuietThumb {
        source: PathBuf,
        px: u32,
        path: std::result::Result<PathBuf, String>,
    },
    QuietFolders {
        library: String,
        result: std::result::Result<Vec<QuietFolder>, String>,
    },
    QuietFolderCreated {
        library: String,
        result: std::result::Result<String, String>,
    },
    QuietCliDone(std::result::Result<String, String>),
    /// 启动扫描的单项结果：失联标记、新版本、推送计数与刷新后的条目。
    QuietSyncItem {
        id: ItemId,
        lost: bool,
        version: Option<QuietVersion>,
        pushed: usize,
        pending: usize,
        item: Option<Item>,
    },
    /// 启动扫描结束；`error` 为整体不可用原因（如未安装 CLI）。
    QuietScanDone {
        error: Option<String>,
    },
    /// 实时推送结束。
    QuietNotesPushed {
        id: ItemId,
        pushed: usize,
        pending: usize,
        error: Option<String>,
        item: Option<Item>,
    },
    /// 解除关联结果。
    QuietUnlinked {
        id: ItemId,
        result: std::result::Result<Item, String>,
    },
    /// 版本列表。
    QuietVersions {
        id: ItemId,
        result: std::result::Result<Vec<QuietVersion>, String>,
    },
    /// 单个版本快照全文。
    QuietVersionContent {
        id: ItemId,
        file: String,
        result: std::result::Result<String, String>,
    },
    /// 本地桥捕获落库完成（新增/重复数，成功后刷新列表）。
    CaptureSaved {
        accepted: usize,
        duplicates: usize,
    },
    /// 粘贴链接秒存完成。
    VideoIntakeDone {
        result: std::result::Result<VideoIntakeNotice, String>,
    },
    /// 视频下载进度；`phase` 为 `download` / `remux`。
    VideoDownloadProgress {
        id: ItemId,
        phase: &'static str,
        downloaded: u64,
        total: Option<u64>,
    },
    /// 视频下载结束（成功或失败）。
    VideoDownloadDone {
        id: ItemId,
        result: std::result::Result<fullfold_core::video::VideoDownloadSummary, String>,
    },
    /// 视频引擎检测结果（进入设置页或安装完成后各查一次）。
    VideoEnginesReport {
        result: std::result::Result<VideoEnginesReport, String>,
    },
    /// 视频引擎安装进度：`stage` 为 `download` / `verify` / `extract` / `retry`。
    VideoEngineProgress {
        tool: fullfold_core::video::EngineTool,
        stage: &'static str,
        downloaded: u64,
        total: Option<u64>,
    },
    /// 视频引擎安装结束。
    VideoEngineInstalled {
        tool: fullfold_core::video::EngineTool,
        result: std::result::Result<PathBuf, String>,
    },
    Notice(String),
    Rescanned(std::result::Result<(), String>),
    /// 正文副表回填结束：`indexed` 为本次回填条数，`ms` 为总耗时。
    BodyBackfillDone {
        indexed: usize,
        ms: u64,
    },
}

/// 需要竖裁时返回 (top, height)；横向封面返回 None。
#[cfg(not(target_family = "wasm"))]
fn cover_band(width: u32, height: u32, aspect: f32) -> Option<(u32, u32)> {
    let band = ((width as f32 / aspect).round() as u32).clamp(1, height);
    (height > band + 1).then_some(((height - band) / 2, band))
}

fn err(e: CoreError) -> String {
    e.to_string()
}

#[cfg(not(target_family = "wasm"))]
fn unique_dest(dir: &std::path::Path, filename: &str) -> PathBuf {
    let base = std::path::Path::new(filename);
    let stem = base
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    let ext = base.extension().and_then(|s| s.to_str()).unwrap_or("");
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    for i in 1..10_000 {
        let name = if ext.is_empty() {
            format!("{stem}_{i}")
        } else {
            format!("{stem}_{i}.{ext}")
        };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}_copy"))
}

/// 后台消息出口：每发一条 UI 消息就顺带打一次「有消息」唤醒信号。
/// 信号通道容量 1，忙碌时多次发送会合并成一次跨线程唤醒；UI 侧消费完消息后
/// 空闲即零轮询，不再靠帧回路轮询接收端。
#[derive(Clone)]
struct MsgSink {
    msgs: async_channel::Sender<Msg>,
    wake: async_channel::Sender<()>,
}

impl MsgSink {
    #[cfg(not(target_family = "wasm"))]
    fn send(&self, msg: Msg) -> std::result::Result<(), async_channel::SendError<Msg>> {
        let out = self.msgs.send_blocking(msg);
        let _ = self.wake.try_send(());
        out
    }

    /// 浏览器是单线程：没有 blocking 唤醒原语，无界通道用 try_send 等价。
    #[cfg(target_family = "wasm")]
    fn send(&self, msg: Msg) -> std::result::Result<(), async_channel::SendError<Msg>> {
        let _ = self.msgs.try_send(msg);
        let _ = self.wake.try_send(());
        Ok(())
    }
}

struct Worker {
    backend: Option<SharedBackend>,
    shared: Arc<Mutex<Option<SharedBackend>>>,
    tx: MsgSink,
}

impl Worker {
    fn set_backend(&mut self, next: SharedBackend) {
        self.backend = Some(next.clone());
        if let Ok(mut guard) = self.shared.lock() {
            *guard = Some(next);
        }
    }

    fn run(&mut self, job: Job) {
        #[cfg(target_family = "wasm")]
        if self.run_web(&job) {
            return;
        }
        match job {
            #[cfg(not(target_family = "wasm"))]
            Job::Open { path } => match Fullfold::open(&path) {
                Ok(core) => {
                    let shared: SharedBackend = Arc::new(core);
                    self.set_backend(shared.clone());
                    let _ = self.tx.send(Msg::Opened(Ok(shared.info())));
                }
                Err(e) => {
                    let _ = self.tx.send(Msg::Opened(Err(err(e))));
                }
            },
            #[cfg(fullfold_dev_edition)]
            Job::SeedDevSamples { ffmpeg } => {
                let result = match &self.backend {
                    Some(backend) => backend
                        .dev_samples_seed(ffmpeg.as_deref())
                        .map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::DevSamples(result));
            }
            Job::SetFake => {
                #[cfg(not(target_family = "wasm"))]
                let fake: SharedBackend = Arc::new(FakeBackend::new_seeded(10_000));
                #[cfg(target_family = "wasm")]
                let fake: SharedBackend = Arc::new(crate::web_demo::DemoBackend::new());
                self.set_backend(fake.clone());
                let _ = self.tx.send(Msg::Opened(Ok(fake.info())));
            }
            Job::Query {
                generation,
                filter,
                sort,
            } => {
                let page = match &self.backend {
                    Some(b) => b.query(&filter, sort, 0, 50_000).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Query { generation, page });
            }
            Job::Counts(scope) => {
                let r = match &self.backend {
                    Some(b) => b.counts_for(scope).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Counts(r));
            }
            Job::Tags(scope) => {
                let r = match &self.backend {
                    Some(b) => b.tags_for(scope).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Tags(r));
            }
            Job::Folders(scope) => {
                let r = match &self.backend {
                    Some(b) => b.folders_for(scope).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Folders(r));
            }
            Job::Item { id, want_exif } => match &self.backend {
                Some(b) => {
                    let item = b.item(&id).map_err(err);
                    let exif = if want_exif {
                        Some(b.exif(&id).map_err(err))
                    } else {
                        None
                    };
                    let _ = self.tx.send(Msg::Item { id, item, exif });
                }
                None => {
                    let _ = self.tx.send(Msg::Item {
                        id,
                        item: Err("尚未打开图库".into()),
                        exif: None,
                    });
                }
            },
            Job::Items(ids) => {
                let mut out = Vec::new();
                if let Some(b) = &self.backend {
                    for id in ids {
                        if let Ok(item) = b.item(&id) {
                            out.push(item);
                        }
                    }
                }
                let _ = self.tx.send(Msg::Items(out));
            }
            Job::Patch { id, patch } => {
                let result = match &self.backend {
                    Some(b) => b.patch(&id, &patch).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Patched { id, result });
            }
            Job::PatchMany { ids, patch } => {
                let result = match &self.backend {
                    Some(b) => b.patch_many(&ids, &patch).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "patch_many",
                    result,
                });
            }
            Job::Trash(ids) => {
                let result = match &self.backend {
                    Some(b) => b.trash(&ids).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "trash",
                    result,
                });
            }
            Job::Restore(ids) => {
                let result = match &self.backend {
                    Some(b) => b.restore(&ids).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "restore",
                    result,
                });
            }
            Job::Purge(ids) => {
                let result = match &self.backend {
                    Some(b) => b.purge(&ids).map(|_| ()).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "purge",
                    result,
                });
            }
            Job::EmptyTrash => {
                let result = match &self.backend {
                    Some(b) => b.empty_trash().map(|_| ()).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "empty_trash",
                    result,
                });
            }
            Job::CreateFolder {
                name,
                parent,
                scope,
            } => {
                let result = match &self.backend {
                    Some(b) => b
                        .create_folder_in(&name, parent.as_ref(), scope)
                        .map(|_| ())
                        .map_err(err),
                    None => Err("尚未打开库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "create_folder",
                    result,
                });
            }
            Job::CreateTag { name, scope } => {
                let result = match &self.backend {
                    Some(b) => b.create_tag(&name, scope).map(|_| ()).map_err(err),
                    None => Err("尚未打开库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "create_tag",
                    result,
                });
            }
            Job::DeleteTag { name, scope } => {
                let result = match &self.backend {
                    Some(b) => b.delete_tag(&name, scope).map_err(err),
                    None => Err("尚未打开库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "delete_tag",
                    result,
                });
            }
            Job::RenameFolder { id, name } => {
                let result = match &self.backend {
                    Some(b) => b.rename_folder(&id, &name).map(|_| ()).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "rename_folder",
                    result,
                });
            }
            Job::SetFolderColor { id, color } => {
                let result = match &self.backend {
                    Some(b) => b
                        .set_folder_color(&id, color.as_deref())
                        .map(|_| ())
                        .map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "set_folder_color",
                    result,
                });
            }
            Job::DeleteFolder(id) => {
                let result = match &self.backend {
                    Some(b) => b.delete_folder(&id).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "delete_folder",
                    result,
                });
            }
            Job::MoveFolder { id, new_parent } => {
                let result = match &self.backend {
                    Some(b) => b
                        .move_folder(&id, new_parent.as_ref())
                        .map(|_| ())
                        .map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "move_folder",
                    result,
                });
            }
            Job::ImportInto { sources, folder } => match &self.backend {
                Some(b) => {
                    let tx = self.tx.clone();
                    let mut progress = |p: ImportProgress| {
                        let _ = tx.send(Msg::ImportProgress(p));
                    };
                    let result = b.import(sources, &mut progress).map_err(err);
                    if let (Ok(report), Some(fid)) = (&result, folder) {
                        if !report.imported_ids.is_empty() {
                            let patch = Patch {
                                add_folders: vec![fid],
                                ..Default::default()
                            };
                            let _ = b.patch_many(&report.imported_ids, &patch);
                        }
                    }
                    let _ = self.tx.send(Msg::ImportDone(result));
                }
                None => {
                    let _ = self.tx.send(Msg::ImportDone(Err("尚未打开图库".into())));
                }
            },
            Job::Thumb { id, px } => {
                let result = match &self.backend {
                    Some(b) => {
                        let thumb = b.thumbnail(&id, px).map_err(err);
                        #[cfg(not(target_family = "wasm"))]
                        let thumb = thumb.map(|path| article_card_cover(b, &id, px, &path));
                        thumb
                    }
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Thumb {
                    id,
                    px,
                    path: result,
                });
            }
            Job::OriginalForPreview(id) => {
                let result = match &self.backend {
                    // 灯箱展示派生 PNG（SVG/TIFF/BMP/ICO）；复制/导出仍走 original_path。
                    Some(b) => b.preview_path(&id).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OriginalPath { id, path: result });
            }
            Job::CopyItems(ids) => match &self.backend {
                Some(b) => {
                    let mut paths = Vec::new();
                    for id in &ids {
                        if let Ok(p) = b.original_path(id) {
                            paths.push(p);
                        }
                    }
                    if paths.is_empty() {
                        let _ = self.tx.send(Msg::CopyReady {
                            paths,
                            image_bytes: None,
                            error: Some("找不到可复制的原图文件".into()),
                        });
                    } else {
                        #[cfg(target_family = "wasm")]
                        {
                            // 网页演示：把演示素材 URL 抓成字节，复制真位图而不是伪路径文本。
                            if paths.len() == 1 {
                                if let Some(url) = crate::web_demo::asset_url(&paths[0]) {
                                    let ext = paths[0]
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .unwrap_or("png")
                                        .to_lowercase();
                                    let tx = self.tx.clone();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let msg = match crate::web_demo::fetch_bytes(&url).await {
                                            Ok(bytes) => Msg::CopyReady {
                                                paths: Vec::new(),
                                                image_bytes: Some((bytes, ext)),
                                                error: None,
                                            },
                                            Err(e) => Msg::CopyReady {
                                                paths: Vec::new(),
                                                image_bytes: None,
                                                error: Some(format!("复制图片失败：{e}")),
                                            },
                                        };
                                        let _ = tx.send(msg);
                                    });
                                    return;
                                }
                            }
                            let _ = self.tx.send(Msg::Notice(
                                "网页演示版只支持单张图片复制".into(),
                            ));
                            return;
                        }
                        #[cfg(target_family = "wasm")]
                        let image_bytes: Option<(Vec<u8>, String)> = None;
                        #[cfg(not(target_family = "wasm"))]
                        let image_bytes = if paths.len() == 1 {
                            let is_img = b
                                .item(&ids[0])
                                .map(|it| it.kind == ItemKind::Image)
                                .unwrap_or(false);
                            if is_img {
                                let p = &paths[0];
                                let ext = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("png")
                                    .to_lowercase();
                                // SVG 等 GPUI 剪贴板解不了的格式只复制文件路径。
                                let clipboard_image = matches!(
                                    ext.as_str(),
                                    "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif"
                                        | "tiff" | "ico"
                                );
                                clipboard_image.then(|| std::fs::read(p).ok()).flatten().map(|bytes| (bytes, ext))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let _ = self.tx.send(Msg::CopyReady {
                            paths,
                            image_bytes,
                            error: None,
                        });
                    }
                }
                None => {
                    let _ = self.tx.send(Msg::CopyReady {
                        paths: Vec::new(),
                        image_bytes: None,
                        error: Some("尚未打开图库".into()),
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::RevealInFinder(id) => match &self.backend {
                Some(b) => match b.original_path(&id) {
                    Ok(path) => {
                        #[cfg(target_os = "macos")]
                        let status = Command::new("open").arg("-R").arg(&path).status();
                        #[cfg(target_os = "windows")]
                        let status = Command::new("explorer")
                            .arg(format!("/select,{}", path.display()))
                            .status();
                        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                        let status = Command::new("xdg-open")
                            .arg(path.parent().unwrap_or(&path))
                            .status();
                        if let Err(e) = status {
                            let _ = self.tx.send(Msg::Notice(format!("无法定位文件：{e}")));
                        }
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Notice(err(e)));
                    }
                },
                None => {}
            },
            #[cfg(not(target_family = "wasm"))]
            Job::OpenExternal(id) => match &self.backend {
                Some(b) => match b.original_path(&id) {
                    Ok(path) => {
                        #[cfg(target_os = "macos")]
                        let status = Command::new("open").arg(&path).status();
                        #[cfg(target_os = "windows")]
                        let status = Command::new("cmd")
                            .args(["/C", "start", ""])
                            .arg(&path)
                            .status();
                        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                        let status = Command::new("xdg-open").arg(&path).status();
                        if let Err(e) = status {
                            let _ = self.tx.send(Msg::Notice(format!("无法外部打开：{e}")));
                        }
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Notice(err(e)));
                    }
                },
                None => {}
            },
            #[cfg(not(target_family = "wasm"))]
            Job::Export { ids, dest_dir } => match &self.backend {
                Some(b) => {
                    let mut ok = 0usize;
                    let mut fail = 0usize;
                    for id in &ids {
                        let item_res = b.item(id);
                        let path_res = b.original_path(id);
                        match (item_res, path_res) {
                            (Ok(item), Ok(src)) => {
                                let name = if item.original_filename.trim().is_empty() {
                                    format!("{}.{}", item.title, item.ext)
                                } else {
                                    item.original_filename.clone()
                                };
                                let dst = unique_dest(&dest_dir, &name);
                                if std::fs::copy(&src, &dst).is_ok() {
                                    ok += 1;
                                } else {
                                    fail += 1;
                                }
                            }
                            _ => fail += 1,
                        }
                    }
                    let msg = if fail == 0 {
                        format!("已导出 {ok} 张原图到 {}", dest_dir.display())
                    } else {
                        format!("导出完成：成功 {ok}，失败 {fail}")
                    };
                    let _ = self.tx.send(Msg::Notice(msg));
                }
                None => {
                    let _ = self.tx.send(Msg::Notice("尚未打开图库".into()));
                }
            },
            Job::ArticleMeta(id) => {
                let result = match &self.backend {
                    Some(b) => match b.item(&id) {
                        Ok(item) => {
                            // original_path 对文章返回封面或正文，向上找 item.json 得条目目录。
                            #[cfg(not(target_family = "wasm"))]
                            let dir = b.original_path(&id).ok().and_then(|p| {
                                let mut cur = p.parent();
                                while let Some(d) = cur {
                                    if d.join("item.json").is_file() {
                                        return Some(d.to_path_buf());
                                    }
                                    cur = d.parent();
                                }
                                None
                            });
                            // 网页演示库没有磁盘目录：正文直接随 ArticleDoc.text 送达。
                            #[cfg(target_family = "wasm")]
                            let dir: Option<PathBuf> = None;
                            Ok((item, dir))
                        }
                        Err(e) => Err(err(e)),
                    },
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::ArticleMeta { id, result });
            }
            Job::ArticleDoc(id) => {
                let markdown = match &self.backend {
                    Some(b) => match b.article(&id) {
                        #[cfg(not(target_family = "wasm"))]
                        Ok(doc) => std::fs::read_to_string(&doc.markdown_path).map_err(|e| {
                            format!("读取正文失败：{e}")
                        }),
                        // 网页演示库把 Markdown 正文放在 ArticleDoc.text 里（无磁盘）。
                        #[cfg(target_family = "wasm")]
                        Ok(doc) => Ok(doc.text),
                        Err(e) => Err(err(e)),
                    },
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::ArticleDoc { id, markdown });
            }
            Job::ArticleFull(id) => {
                match &self.backend {
                    Some(b) => match b.item(&id) {
                        Ok(item) => {
                            let video = (item.kind == ItemKind::Video)
                                .then(|| b.video_state(&id).ok())
                                .flatten()
                                .map(|state| ReaderVideoState {
                                    ready: state.ready,
                                    file: state.file,
                                });
                            #[cfg(not(target_family = "wasm"))]
                            let dir = b.original_path(&id).ok().and_then(|p| {
                                let mut cur = p.parent();
                                while let Some(d) = cur {
                                    if d.join("item.json").is_file() {
                                        return Some(d.to_path_buf());
                                    }
                                    cur = d.parent();
                                }
                                None
                            });
                            #[cfg(target_family = "wasm")]
                            let dir: Option<PathBuf> = None;
                            let (markdown, snapshot) = if item.kind == ItemKind::Article {
                                match b.article(&id) {
                                    #[cfg(not(target_family = "wasm"))]
                                    Ok(doc) => {
                                        let md = std::fs::read_to_string(&doc.markdown_path)
                                            .map_err(|e| format!("读取正文失败：{e}"));
                                        let snap = doc.html_path.filter(|path| path.is_file());
                                        (Some(md), snap)
                                    }
                                    #[cfg(target_family = "wasm")]
                                    Ok(doc) => (Some(Ok(doc.text)), None),
                                    Err(e) => (Some(Err(err(e))), None),
                                }
                            } else {
                                (None, None)
                            };
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Ok(item),
                                dir,
                                markdown,
                                snapshot,
                                video,
                            });
                        }
                        Err(e) => {
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Err(err(e)),
                                dir: None,
                                markdown: None,
                                snapshot: None,
                                video: None,
                            });
                        }
                    },
                    None => {
                        let _ = self.tx.send(Msg::ArticleFull {
                            id,
                            item: Err("尚未打开图库".into()),
                            dir: None,
                            markdown: None,
                            snapshot: None,
                            video: None,
                        });
                    }
                }
            }
            Job::OpenUrl(url) => {
                #[cfg(not(target_family = "wasm"))]
                if let Err(e) = open_url_external(&url) {
                    let _ = self.tx.send(Msg::Notice(format!("无法打开链接：{e}")));
                }
                #[cfg(target_family = "wasm")]
                {
                    if !crate::web_demo::open_url(&url) {
                        let _ = self.tx.send(Msg::Notice("浏览器拦截了新窗口".into()));
                    }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::OpenPath(path) => {
                if let Err(e) = open_path_external(&path) {
                    let _ = self.tx.send(Msg::Notice(format!("无法打开文件：{e}")));
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::RevealPath { path } => {
                reveal_in_file_manager(&path);
            }
            #[cfg(not(target_family = "wasm"))]
            Job::CopyQuietImage { path } => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png")
                    .to_lowercase();
                let clipboard_image = matches!(
                    ext.as_str(),
                    "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico"
                );
                let bytes = clipboard_image.then(|| std::fs::read(&path).ok()).flatten();
                let _ = self.tx.send(Msg::CopyReady {
                    paths: vec![path],
                    image_bytes: bytes.map(|b| (b, ext)),
                    error: None,
                });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietLoadLibraries => {
                let result = match quiet_cli::find_quiet_bin() {
                    Some(bin) => quiet_cli::list_libraries(&bin).map(|libs| (bin, libs)),
                    None => Err("未检测到 quiet CLI（可在 Quiet 设置 → 连接 Agent 中安装命令行工具）".into()),
                };
                let _ = self.tx.send(Msg::QuietLibraries(result));
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietGalleryScan {
                repo_id,
                root,
                cache,
                cancel,
            } => {
                let started = std::time::Instant::now();
                let mut last_report = started - std::time::Duration::from_secs(1);
                let outcome = fullfold_core::quiet_gallery::scan_with_progress(
                    &root,
                    Some(&cache),
                    |progress| {
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            return false;
                        }
                        if last_report.elapsed() >= std::time::Duration::from_millis(150) {
                            last_report = std::time::Instant::now();
                            let _ = self.tx.send(Msg::QuietGalleryProgress {
                                repo_id: repo_id.clone(),
                                progress: *progress,
                            });
                        }
                        true
                    },
                );
                match outcome {
                    Ok(scan) => {
                        let result = Ok(QuietGalleryOutcome {
                            root,
                            gallery: scan.gallery,
                            scan_ms: started.elapsed().as_millis() as u64,
                            cache_used: scan.stats.cache_loaded,
                        });
                        let _ = self.tx.send(Msg::QuietGalleryScanned { repo_id, result });
                    }
                    Err(fullfold_core::CoreError::Canceled) => {
                        let _ = self.tx.send(Msg::QuietGalleryCanceled { repo_id });
                    }
                    Err(e) => {
                        let _ = self
                            .tx
                            .send(Msg::QuietGalleryScanned { repo_id, result: Err(e.to_string()) });
                    }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietThumb { source, px } => {
                let result = match &self.backend {
                    Some(b) => b.quiet_thumbnail(&source, px).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::QuietThumb { source, px, path: result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietLoadFolders { bin, library } => {
                let result = quiet_cli::list_folders(&bin, &library);
                let _ = self.tx.send(Msg::QuietFolders { library, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietCreateFolder {
                bin,
                library,
                parent_in,
                name,
            } => {
                let result = quiet_cli::create_folder(&bin, &parent_in, &name);
                let _ = self.tx.send(Msg::QuietFolderCreated { library, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietCliImport {
                bin,
                ids,
                target_in,
                title_override,
                include_highlights,
                open_after,
                library_root,
                cli_library,
                relink,
            } => {
                match &self.backend {
                    Some(b) => {
                        let backend = b.clone();
                        let tx = self.tx.clone();
                        // 批量导出要与列表/搜索/切目录并行，不能占着后台查询队列。
                        let _ = thread::Builder::new()
                            .name("fullfold-quiet-import".into())
                            .spawn(move || {
                                let result = quiet_import(
                                    &backend,
                                    &bin,
                                    &ids,
                                    &target_in,
                                    title_override.as_deref(),
                                    include_highlights,
                                    open_after,
                                    library_root.as_deref(),
                                    cli_library.as_deref(),
                                    relink,
                                );
                                let _ = tx.send(Msg::QuietCliDone(result));
                            });
                    }
                    None => {
                        let _ = self.tx.send(Msg::QuietCliDone(Err("尚未打开图库".into())));
                    }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietSyncScan => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-quiet-scan".into())
                        .spawn(move || quiet_sync_scan(&backend, &tx));
                }
                None => {
                    let _ = self.tx.send(Msg::QuietScanDone {
                        error: Some("尚未打开图库".into()),
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::QuietPushNotes { id, enqueue } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-quiet-push".into())
                        .spawn(move || {
                            let (item, pushed, pending, error) =
                                quiet_push_notes(&backend, &id, enqueue);
                            let _ = tx.send(Msg::QuietNotesPushed {
                                id,
                                pushed,
                                pending,
                                error,
                                item,
                            });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::QuietNotesPushed {
                        id,
                        pushed: 0,
                        pending: 0,
                        error: Some("尚未打开图库".into()),
                        item: None,
                    });
                }
            },
            #[cfg(not(target_family = "wasm"))]
            Job::QuietOpenDoc { bin, library, doc } => {
                if let Err(e) = quiet_cli::open_doc(&bin, &doc, library.as_deref()) {
                    let _ = self.tx.send(Msg::Notice(format!("无法在 Quiet 中打开：{e}")));
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietUnlink { id } => {
                let result = match &self.backend {
                    Some(b) => b.quiet_unlink(&id).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::QuietUnlinked { id, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietVersions(id) => {
                let result = match &self.backend {
                    Some(b) => b.quiet_versions(&id).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::QuietVersions { id, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietVersionRead { id, file } => {
                let result = match &self.backend {
                    Some(b) => b.quiet_version_read(&id, &file).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::QuietVersionContent { id, file, result });
            }
            #[cfg(not(target_family = "wasm"))]
            Job::QuietExport { id, dest } => {
                let result = match &self.backend {
                    Some(b) => match b.export_quiet(&id) {
                        Ok(quiet) => (|| -> std::result::Result<PathBuf, String> {
                            let dst = unique_dest(
                                dest.parent().unwrap_or(std::path::Path::new(".")),
                                &dest
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_else(|| "article.xml".into()),
                            );
                            let Some(parent) = dst.parent() else {
                                return Err("导出路径没有父目录".to_string());
                            };
                            if let Err(e) = std::fs::create_dir_all(parent) {
                                return Err(format!("创建导出目录失败：{e}"));
                            }
                            let (xml, created) = match stage_xml_assets(
                                &quiet.xml,
                                &quiet.assets,
                                &quiet.asset_names,
                                &id,
                                Some(parent),
                            ) {
                                Ok(staged) => staged,
                                Err(e) => return Err(e),
                            };
                            if let Err(e) = std::fs::write(&dst, xml.as_bytes()) {
                                for path in created {
                                    let _ = std::fs::remove_file(path);
                                }
                                return Err(format!("写入 XML 失败：{e}"));
                            }
                            Ok(dst)
                        })(),
                        Err(e) => Err(err(e)),
                    },
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::QuietDone(result));
            }
            #[cfg(not(target_family = "wasm"))]
            Job::SaveCapture { payload, reply } => {
                // 在独立线程执行捕获（避免偶发外链下载阻塞主后台查询队列）
                match &self.backend {
                    Some(b) => {
                        let backend = b.clone();
                        let tx = self.tx.clone();
                        let _ = thread::Builder::new()
                            .name("fullfold-capture".into())
                            .spawn(move || {
                                let mut noop = |_: ImportProgress| {};
                                let result = backend.save_capture(&payload, &mut noop).map_err(err);
                                if let Ok(report) = &result {
                                    let _ = tx.send(Msg::CaptureSaved {
                                        accepted: report.accepted,
                                        duplicates: report.duplicates,
                                    });
                                }
                                let _ = reply.send(result);
                            });
                    }
                    None => {
                        let _ = reply.send(Err("尚未打开图库".into()));
                    }
                }
            }
            Job::SaveVideoCapture { request, reply } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-save".into())
                        .spawn(move || {
                            let result = backend
                                .save_video_clipping(&request)
                                .map_err(|error| error.to_string());
                            if let Ok(outcome) = &result {
                                let _ = tx.send(Msg::CaptureSaved {
                                    accepted: usize::from(!outcome.duplicate),
                                    duplicates: usize::from(outcome.duplicate),
                                });
                            }
                            let _ = reply.send(result);
                        });
                }
                None => {
                    let _ = reply.send(Err("尚未打开图库".into()));
                }
            },
            Job::VideoProbeAndSave { url } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-intake".into())
                        .spawn(move || {
                            let result = (|| -> std::result::Result<VideoIntakeNotice, String> {
                                let tools = crate::video_extras::installed_probe_toolset()?;
                                let probe = fullfold_core::video::probe_url(&tools, &url, None)
                                    .map_err(|error| error.to_string())?;
                                let request = fullfold_core::video::VideoClippingRequest {
                                    page_url: probe.webpage_url.clone().unwrap_or(url),
                                    media_url: None,
                                    title: probe.title.clone(),
                                    poster: probe.thumbnail_url.clone(),
                                    platform: probe.platform.clone(),
                                    captured_at: None,
                                    duration_ms: Some(probe.duration_ms),
                                    expected_bytes: probe.expected_bytes,
                                };
                                let outcome = backend
                                    .save_video_clipping(&request)
                                    .map_err(|error| error.to_string())?;
                                Ok(VideoIntakeNotice {
                                    id: outcome.id,
                                    title: probe.title,
                                    duplicate: outcome.duplicate,
                                    expected_bytes: probe.expected_bytes,
                                })
                            })();
                            let _ = tx.send(Msg::VideoIntakeDone { result });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::VideoIntakeDone {
                        result: Err("尚未打开图库".into()),
                    });
                }
            },
            Job::VideoBridgeIntake { request, job_id } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-bridge".into())
                        .spawn(move || {
                            let platform = match request.platform {
                                fullfold_bridge::VideoPlatform::X => "x",
                                fullfold_bridge::VideoPlatform::Weibo => "weibo",
                                fullfold_bridge::VideoPlatform::Xiaohongshu => "xiaohongshu",
                                fullfold_bridge::VideoPlatform::Generic => "generic",
                            };
                            let core_request = fullfold_core::video::VideoClippingRequest {
                                page_url: request.page_url,
                                media_url: request.media_url,
                                title: request.title,
                                poster: request.poster,
                                platform: Some(platform.to_string()),
                                captured_at: Some(request.captured_at),
                                duration_ms: None,
                                expected_bytes: None,
                            };
                            match backend.save_video_clipping(&core_request) {
                                Ok(outcome) => {
                                    let _ = tx.send(Msg::VideoIntakeDone {
                                        result: Ok(VideoIntakeNotice {
                                            id: outcome.id,
                                            title: core_request.title,
                                            duplicate: outcome.duplicate,
                                            expected_bytes: None,
                                        }),
                                    });
                                }
                                // 契约：桥「存视频」入库失败只写日志，不回显给扩展。
                                Err(error) => {
                                    eprintln!("[bridge] video intake failed job={job_id}: {error}");
                                }
                            }
                        });
                }
                None => {
                    eprintln!("[bridge] video intake skipped job={job_id}: 尚未打开图库");
                }
            },
            Job::VideoDownload { id, cancel, cookie } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-download".into())
                        .spawn(move || {
                            let result = (|| -> std::result::Result<
                                fullfold_core::video::VideoDownloadSummary,
                                String,
                            > {
                                let tools = crate::video_extras::installed_toolset()?;
                                let options = fullfold_core::video::VideoDownloadOptions {
                                    cookie_header: cookie,
                                };
                                let mut last_sent = 0u64;
                                backend
                                    .download_video(&id, &tools, &options, &cancel, &mut |event| {
                                        use fullfold_core::video::{
                                            VideoDownloadEvent, VideoPhase,
                                        };
                                        let (phase, downloaded, total) = match event {
                                            VideoDownloadEvent::Phase(VideoPhase::Downloading) => {
                                                ("download", last_sent, None)
                                            }
                                            VideoDownloadEvent::Phase(VideoPhase::Remuxing) => {
                                                ("remux", last_sent, None)
                                            }
                                            VideoDownloadEvent::Progress {
                                                downloaded,
                                                total,
                                            } => ("download", downloaded, total),
                                            // 重试提示走 CLI / 日志；卡片进度不因重试刷新。
                                            VideoDownloadEvent::Retry { .. } => return,
                                        };
                                        // 进度回执节流到 1MB 粒度，避免大文件刷爆消息通道。
                                        let big_step =
                                            downloaded.saturating_sub(last_sent) >= 1024 * 1024;
                                        let phase_change = matches!(phase, "remux");
                                        if big_step || phase_change {
                                            last_sent = downloaded;
                                            let _ = tx.send(Msg::VideoDownloadProgress {
                                                id: id.clone(),
                                                phase,
                                                downloaded,
                                                total,
                                            });
                                        }
                                    })
                                    .map_err(|error| {
                                        // 原始错误只进日志；界面给中文人话与重试指引。
                                        eprintln!(
                                            "[video] download failed id={id}: {error}"
                                        );
                                        crate::video_intake::download_error_text(&error)
                                    })
                            })();
                            let _ = tx.send(Msg::VideoDownloadDone { id, result });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::VideoDownloadDone {
                        id,
                        result: Err("尚未打开图库".into()),
                    });
                }
            },
            Job::VideoEnginesStatus => {
                let dir = crate::video_extras::engines_dir();
                let mut rows = Vec::new();
                for tool in [
                    fullfold_core::video::EngineTool::YtDlp,
                    fullfold_core::video::EngineTool::Ffmpeg,
                ] {
                    let preview = fullfold_core::video::engine_preview(tool);
                    let installed = fullfold_core::video::is_installed(tool, &dir);
                    let path = if installed {
                        let mut skip = |_: fullfold_core::video::EngineInstallEvent| {};
                        fullfold_core::video::ensure_engine(
                            tool,
                            &dir,
                            &fullfold_core::video::EngineInstallOptions::default(),
                            &mut skip,
                        )
                        .ok()
                    } else {
                        None
                    };
                    rows.push(VideoEngineRow {
                        tool,
                        installed,
                        path,
                        version: preview.as_ref().map(|p| p.version.clone()),
                        bytes: preview.and_then(|p| p.bytes),
                    });
                }
                let _ = self.tx.send(Msg::VideoEnginesReport {
                    result: Ok(VideoEnginesReport { dir, rows }),
                });
            }
            Job::VideoEnginesInstall { tool } => {
                let dir = crate::video_extras::engines_dir();
                let tx = self.tx.clone();
                let _ = thread::Builder::new()
                    .name("fullfold-video-engine-install".into())
                    .spawn(move || {
                        let mut last_sent = 0u64;
                        let result = fullfold_core::video::ensure_engine(
                            tool,
                            &dir,
                            &fullfold_core::video::EngineInstallOptions::default(),
                            &mut |event| {
                                use fullfold_core::video::EngineInstallEvent as E;
                                let (stage, downloaded, total) = match event {
                                    E::Downloading { downloaded, total } => {
                                        ("download", downloaded, total)
                                    }
                                    E::Verifying => ("verify", last_sent, None),
                                    E::Extracting => ("extract", last_sent, None),
                                    E::Retry { .. } => ("retry", last_sent, None),
                                };
                                let big_step =
                                    downloaded.saturating_sub(last_sent) >= 1024 * 1024;
                                let phase_change = !matches!(stage, "download");
                                if big_step || phase_change {
                                    last_sent = downloaded;
                                    let _ = tx.send(Msg::VideoEngineProgress {
                                        tool,
                                        stage,
                                        downloaded,
                                        total,
                                    });
                                }
                            },
                        )
                        .map_err(|error| error.to_string());
                        let _ = tx.send(Msg::VideoEngineInstalled { tool, result });
                    });
            },

            Job::BodyBackfill => {
                if let Some(b) = &self.backend {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    // 独立线程：与查询/列表并行，批间让出，不占后台查询队列。
                    let _ = thread::Builder::new()
                        .name("fullfold-body-backfill".into())
                        .spawn(move || {
                            let started = std::time::Instant::now();
                            let mut indexed = 0usize;
                            let mut batch = 0usize;
                            loop {
                                batch += 1;
                                // 每批 64 条：单次持有索引锁约 0.1–0.3s，回填期间查询不被长批卡住；
                                // 批间让出 20ms，可随时被进程退出打断（游标与内容落库即续跑）。
                                match backend.backfill_body_step(64) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        indexed += n;
                                        crate::logging::line(
                                            "info",
                                            &format!(
                                                "body-backfill batch={batch} indexed={n} total={indexed} elapsed={}ms",
                                                started.elapsed().as_millis()
                                            ),
                                        );
                                        // 批间让出磁盘与索引锁，回填期间界面查询不受挤占。
                                        std::thread::sleep(std::time::Duration::from_millis(20));
                                    }
                                    Err(e) => {
                                        crate::logging::line(
                                            "warn",
                                            &format!("body-backfill failed at batch={batch}: {e}"),
                                        );
                                        break;
                                    }
                                }
                            }
                            let _ = tx.send(Msg::BodyBackfillDone {
                                indexed,
                                ms: started.elapsed().as_millis() as u64,
                            });
                        });
                } else {
                    let _ = self.tx.send(Msg::BodyBackfillDone { indexed: 0, ms: 0 });
                }
            }
            Job::Rescan => {
                let result = match &self.backend {
                    Some(b) => {
                        let mut noop = |_: ImportProgress| {};
                        b.rescan(&mut noop).map_err(err)
                    }
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Rescanned(result));
            }
            #[cfg(target_family = "wasm")]
            _ => {
                let _ = self
                    .tx
                    .send(Msg::Notice("该操作在网页演示版不可用".into()));
            }
        }
    }
}

/// 批量导出到 Quiet：文章走 DocxXML（原位 4 色高亮 + 原生批注），图片仍走 Markdown。
#[allow(clippy::too_many_arguments)]
#[cfg(not(target_family = "wasm"))]
fn quiet_import(
    backend: &SharedBackend,
    bin: &std::path::Path,
    ids: &[ItemId],
    target_in: &str,
    title_override: Option<&str>,
    include_highlights: bool,
    open_after: bool,
    library_root: Option<&std::path::Path>,
    cli_library: Option<&std::path::Path>,
    relink: bool,
) -> std::result::Result<String, String> {
    let multi = ids.len() > 1;
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut ok = 0usize;
    let mut skipped_linked = 0usize;
    let mut last_ok: Option<String> = None;
    for id in ids {
        let item = match backend.item(id) {
            Ok(item) => item,
            Err(e) => {
                failed.push((id.clone(), err(e)));
                continue;
            }
        };
        // 已关联 Quiet 的文章不重复建文档：打开/解除关联走详情入口。
        // 失联后的「重新关联」是例外：按用户意图新建文档并覆盖旧指针。
        if item.kind == ItemKind::Article && item.quiet_doc.is_some() && !relink {
            skipped_linked += 1;
            continue;
        }
        let title = if !multi {
            title_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| item.title.clone())
        } else {
            item.title.clone()
        };
        if item.kind != ItemKind::Article {
            // 图片条目没有正文 XML：沿用 Markdown 导入。
            let result = backend
                .export_quiet_markdown(id, include_highlights)
                .map_err(err)
                .and_then(|exp| {
                    quiet_cli::export_rich_doc(bin, &title, &exp.markdown, target_in, false)
                });
            match result {
                Ok(path) => {
                    ok += 1;
                    last_ok = Some(path);
                }
                Err(e) => failed.push((title, e)),
            }
            continue;
        }

        let export = match backend.export_quiet_docxml(id, include_highlights) {
            Ok(export) => export,
            Err(e) => {
                failed.push((title, err(e)));
                continue;
            }
        };
        let clean_title = quiet_cli::sanitize_quiet_title(&title);
        let xml = replace_xml_title(&export.xml, &clean_title);
        let (xml, created_assets) =
            match stage_xml_assets(&xml, &export.assets, &export.asset_names, id, library_root) {
                Ok(staged) => staged,
                Err(e) => {
                    failed.push((title, e));
                    continue;
                }
            };
        let cleanup_assets = || {
            for path in &created_assets {
                let _ = std::fs::remove_file(path);
            }
        };
        let xml_path = temp_xml_path(id);
        if let Some(parent) = xml_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&xml_path, xml.as_bytes()) {
            cleanup_assets();
            failed.push((title, format!("写入临时 XML 失败：{e}")));
            continue;
        }
        let import = quiet_cli::import_docxml(bin, cli_library, &xml_path, target_in, false);
        let _ = std::fs::remove_file(&xml_path);
        let doc = match import {
            Ok(doc) => doc,
            Err(e) => {
                cleanup_assets();
                failed.push((title, e));
                continue;
            }
        };
        ok += 1;
        last_ok = Some(doc.clone());

        // 导出成功即自动建立双向关联；已随导出推过的批注记为已同步，避免下次误重推。
        let library_name = target_in
            .split('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(target_in)
            .to_string();
        let rev = quiet_cli::info(bin, cli_library, &doc)
            .map(|info| info.rev)
            .unwrap_or_default();
        // 只有随本次导出真正推过批注（内联或汇总兜底）才记为已同步；
        // 未勾选「包含高亮」时批注没进 Quiet，不能预置成已同步。
        let synced_note_ids: Vec<String> = if include_highlights {
            item.highlights
                .iter()
                .filter(|hl| !hl.note.trim().is_empty() && !hl.quote.trim().is_empty())
                .map(|hl| hl.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        let _ = backend.quiet_link(
            id,
            QuietDoc {
                library: library_name,
                library_path: library_root
                    .map(|root| root.to_string_lossy().to_string())
                    .unwrap_or_default(),
                path: doc.clone(),
                last_rev: rev,
                last_synced_at: now_unix_ms(),
                synced_note_ids,
                pending: Vec::new(),
            },
        );

        if include_highlights && !item.highlights.is_empty() {
            let outcome = attach_quiet_comments(
                bin,
                cli_library,
                &doc,
                &item.highlights,
                &export.unplaced,
                &export.blocks,
            );
            let mut fallback: Vec<usize> = outcome.failed;
            for ix in export.unplaced {
                if !fallback.contains(&ix) {
                    fallback.push(ix);
                }
            }
            if !fallback.is_empty() {
                let summary = annotation_summary(&item.highlights, &fallback);
                if !summary.trim().is_empty() {
                    let anchor = quiet_cli::list_blocks(bin, &doc, cli_library)
                        .ok()
                        .and_then(|blocks| summary_anchor(&blocks, &title));
                    if let Err(e) = quiet_cli::insert_summary(
                        bin,
                        cli_library,
                        &doc,
                        anchor.as_deref(),
                        &summary,
                    ) {
                        // 汇总没写进 Quiet：把这些批注落进待推队列，下次启动继续推，绝不丢。
                        let queued: Vec<QuietPendingComment> = fallback
                            .iter()
                            .filter_map(|ix| item.highlights.get(*ix))
                            .filter(|hl| {
                                !hl.note.trim().is_empty() && !hl.quote.trim().is_empty()
                            })
                            .map(|hl| QuietPendingComment {
                                highlight_id: hl.id.clone(),
                                quote: hl.quote.clone(),
                                note: hl.note.clone(),
                                created_at: hl.created_at,
                            })
                            .collect();
                        if !queued.is_empty() {
                            let _ = backend.quiet_note_result(id, &[], queued, None);
                        }
                        failed.push((title, format!("批注兜底写入失败：{e}")));
                        ok = ok.saturating_sub(1);
                        continue;
                    }
                }
            }
        }
    }
    // 批注与兜底都写完之后再打开，避免把半成品页面推到前台。
    if open_after {
        if let Some(path) = last_ok.as_deref() {
            let _ = quiet_cli::open_doc(bin, path, cli_library);
        }
    }
    summarize_quiet_import(ok, skipped_linked, &failed, target_in, multi, last_ok.as_deref())
}

/// 把 `<title>` 换成用户在导出弹窗里确认的标题。
#[cfg(not(target_family = "wasm"))]
fn replace_xml_title(xml: &str, title: &str) -> String {
    if let (Some(start), Some(end)) = (xml.find("<title>"), xml.find("</title>")) {
        if start < end {
            let mut out = String::new();
            out.push_str(&xml[..start]);
            out.push_str("<title>");
            out.push_str(&xml_escape(title));
            out.push_str("</title>");
            out.push_str(&xml[end + "</title>".len()..]);
            return out;
        }
    }
    xml.to_string()
}

#[cfg(not(target_family = "wasm"))]
fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 把本地图片复制进 Quiet 库的 `.assets/`，并把 XML 里的 `.assets/<name>` 换成唯一名。
/// 返回实际写入的路径，调用方在导入失败时据此回滚。
#[cfg(not(target_family = "wasm"))]
fn stage_xml_assets(
    xml: &str,
    assets: &[std::path::PathBuf],
    asset_names: &[String],
    id: &str,
    library_root: Option<&std::path::Path>,
) -> std::result::Result<(String, Vec<std::path::PathBuf>), String> {
    let referenced: Vec<(usize, std::path::PathBuf, String)> = assets
        .iter()
        .enumerate()
        .filter_map(|(seq, path)| {
            let name = asset_names
                .get(seq)
                .cloned()
                .or_else(|| path.file_name().and_then(|n| n.to_str()).map(str::to_string))?;
            let needle = format!("src=\".assets/{}\"", xml_escape(&name));
            xml.contains(&needle).then_some((seq, path.clone(), name))
        })
        .collect();
    if referenced.is_empty() {
        return Ok((xml.to_string(), Vec::new()));
    }
    let Some(root) = library_root else {
        return Err("导出包含本地资源，但未找到目标 Quiet 库路径".to_string());
    };
    let assets_dir = root.join(".assets");
    std::fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("创建 Quiet 资产目录失败：{e}"))?;
    let stamp = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let short_id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let run = ASSET_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut out = xml.to_string();
    let mut created: Vec<std::path::PathBuf> = Vec::new();
    for (seq, path, name) in referenced {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let convert = quiet_cli::needs_png_conversion(&path);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("img")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
            .take(40)
            .collect::<String>();
        let stem = if stem.trim_matches('_').is_empty() { "img" } else { stem.trim_matches('_') };
        let suffix = if convert { "png".to_string() } else { ext.clone() };
        let unique = format!("ff-{short_id}-{run}-{stamp}-{seq}-{stem}.{suffix}");
        let dest = assets_dir.join(&unique);
        let written = if convert {
            quiet_cli::transcode_to_png_named(&path, &dest)
        } else {
            std::fs::copy(&path, &dest).is_ok()
        };
        if !written {
            for path in &created {
                let _ = std::fs::remove_file(path);
            }
            return Err(format!("复制图片资产失败：{}", path.display()));
        }
        created.push(dest);
        out = out.replace(
            &format!("src=\".assets/{}\"", xml_escape(&name)),
            &format!("src=\".assets/{}\"", xml_escape(&unique)),
        );
    }
    Ok((out, created))
}

#[cfg(not(target_family = "wasm"))]
fn temp_xml_path(id: &str) -> std::path::PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(id, &mut hasher);
    std::env::temp_dir().join(format!(
        "fullfold-quiet-{}-{:016x}.xml",
        std::process::id(),
        std::hash::Hasher::finish(&hasher)
    ))
}

/// 把带文字的批注挂到 Quiet 原生评论；返回挂不上的 highlights 下标。
#[cfg(not(target_family = "wasm"))]
struct CommentOutcome {
    failed: Vec<usize>,
}

#[cfg(not(target_family = "wasm"))]
fn normalized_block_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 找到元信息块（作者/日期/标签/原文）的 ref，兜底汇总插在它后面。
#[cfg(not(target_family = "wasm"))]
fn summary_anchor(blocks: &[quiet_cli::QuietBlock], title: &str) -> Option<String> {
    let meta_root = blocks
        .iter()
        .find(|block| {
            let text = block.text.trim_start();
            text.starts_with("作者：")
                || text.starts_with("日期：")
                || text.starts_with("剪藏：")
                || text.starts_with("标签：")
                || text.contains("原文：http")
        })
        .map(|block| block.root.clone());
    // 插在元信息引用块之后、备注/正文之前，不抢标题层级。
    if let Some(root) = meta_root {
        return blocks
            .iter()
            .find(|block| {
                block.depth == 0
                    && block.root != root
                    && !block.text.trim().is_empty()
            })
            .map(|block| block.reference.clone());
    }
    // 没有元信息：插在标题后的第一个正文块之前。
    blocks
        .iter()
        .find(|block| {
            block.depth == 0
                && !block.text.trim().is_empty()
                && block.text.trim() != title.trim()
        })
        .map(|block| block.reference.clone())
}

#[cfg(not(target_family = "wasm"))]
fn block_occurrence(block: &QuietXmlBlock, hl: &crate::api::Highlight, quote: &str) -> usize {
    let total = block.text.matches(quote).count();
    if total <= 1 {
        return 1;
    }
    let rel = hl
        .start
        .saturating_sub(block.start)
        .min(block.source_text.len());
    let before = block.source_text.get(..rel).unwrap_or("");
    let count = before.matches(quote).count();
    let source_total = block.source_text.matches(quote).count();
    // 源码里 quote 的总次数与渲染文本一致时，count+1 对 0..total 全部精确。
    if source_total == total {
        return (count + 1).min(total);
    }
    // 源码被 Markdown 标记打断时按相对位置估算，仍保证落在块内第 1..=total 次。
    let span = block.end.saturating_sub(block.start).max(1);
    let ratio = (hl.start.saturating_sub(block.start) as f64 / span as f64).clamp(0.0, 0.999);
    ((ratio * total as f64).floor() as usize + 1).min(total)
}

#[cfg(not(target_family = "wasm"))]
fn attach_quiet_comments(
    bin: &std::path::Path,
    library: Option<&std::path::Path>,
    doc: &str,
    highlights: &[crate::api::Highlight],
    unplaced: &[usize],
    blocks: &[QuietXmlBlock],
) -> CommentOutcome {
    let annotated = |i: usize| {
        highlights
            .get(i)
            .is_some_and(|hl| !hl.note.trim().is_empty() && !hl.quote.trim().is_empty())
    };
    let cli_blocks = match quiet_cli::list_blocks(bin, doc, library) {
        Ok(blocks) => blocks,
        Err(_) => {
            return CommentOutcome {
                failed: (0..highlights.len())
                    .filter(|i| annotated(*i) && !unplaced.contains(i))
                    .collect(),
            };
        }
    };

    // 生成块 → Quiet ref：按文档顺序做文本匹配，跳过标题/元信息/备注块。
    let mut refs: Vec<Option<String>> = vec![None; blocks.len()];
    let mut cursor = 0usize;
    for (bi, block) in blocks.iter().enumerate() {
        let want = normalized_block_text(&block.text);
        if want.is_empty() {
            continue;
        }
        let mut found = None;
        for (ci, cli) in cli_blocks.iter().enumerate().skip(cursor) {
            let got = normalized_block_text(&cli.text);
            let exact = got == want;
            // 非可批注块只认精确文本；可批注正文才允许长文本包含，短中文绝不靠 contains 拉飞游标。
            let contains = block.commentable
                && want.chars().count() >= 8
                && got.contains(&want);
            if exact || contains {
                found = Some(ci);
                break;
            }
        }
        if let Some(ci) = found {
            if block.commentable {
                refs[bi] = Some(cli_blocks[ci].reference.clone());
            }
            cursor = ci + 1;
        }
    }

    let mut failed: Vec<usize> = Vec::new();
    let mut unsupported = false;
    let mut order: Vec<usize> = (0..highlights.len()).collect();
    order.sort_by_key(|i| (highlights[*i].start, highlights[*i].end));
    for ix in order {
        if unplaced.contains(&ix) {
            continue;
        }
        let hl = &highlights[ix];
        let note = hl.note.trim();
        if note.is_empty() || hl.quote.trim().is_empty() {
            continue;
        }
        if unsupported {
            failed.push(ix);
            continue;
        }
        let quote = hl.quote.trim();
        let mut candidates: Vec<usize> = blocks
            .iter()
            .enumerate()
            .filter(|(bi, block)| {
                block.commentable
                    && block.text.contains(quote)
                    && block.start <= hl.start
                    && hl.start < block.end
                    && refs[*bi].is_some()
            })
            .map(|(bi, _)| bi)
            .collect();
        if candidates.is_empty() {
            // hl.start 明确落在标题/表格/代码块等不可批注块（或跨块）时，宁可兜底，
            // 也不能全篇搜同词挂到无关正文段。
            let inside_known = blocks.iter().any(|block| {
                block.end > block.start && block.start <= hl.start && hl.start < block.end
            });
            if inside_known {
                failed.push(ix);
                continue;
            }
            candidates = blocks
                .iter()
                .enumerate()
                .filter(|(_, block)| block.commentable && block.text.contains(quote))
                .map(|(bi, _)| bi)
                .filter(|bi| refs[*bi].is_some())
                .collect();
        }
        // 嵌套块取最小范围（列表项里的段落等）。
        candidates.sort_by_key(|bi| {
            let b = &blocks[*bi];
            (b.end.saturating_sub(b.start), b.start)
        });
        let Some(&bi) = candidates.first() else {
            failed.push(ix);
            continue;
        };
        let Some(reference) = refs[bi].clone() else {
            failed.push(ix);
            continue;
        };
        let occurrence = block_occurrence(&blocks[bi], hl, quote);
        match quiet_cli::add_comment(
            bin,
            library,
            doc,
            &reference,
            note,
            quote,
            occurrence,
            "Fullfold",
        ) {
            Ok(_rev) => {}
            Err(e) => {
                // CLI 明确说明该目标是引用块根：仅对这一条换不带 --quote 重试，
                // 绝不把它误判成旧版 CLI 而影响文档内其他普通段落。
                if quiet_cli::quote_block_rejects_inline_quote(&e) {
                    if quiet_cli::add_block_comment(
                        bin,
                        library,
                        doc,
                        &reference,
                        note,
                        "Fullfold",
                    )
                    .is_ok()
                    {
                        continue;
                    }
                }
                failed.push(ix);
                if quiet_cli::comment_unsupported(&e) {
                    unsupported = true;
                }
            }
        }
    }
    CommentOutcome { failed }
}

/// 兜底汇总（仅未原位落上/挂上的条目）：没有标题，插在元信息后，不抢大纲层级。
#[cfg(not(target_family = "wasm"))]
fn annotation_summary(highlights: &[crate::api::Highlight], failed: &[usize]) -> String {
    let mut body = String::new();
    let mut indexes = failed.to_vec();
    indexes.sort_unstable();
    indexes.dedup();
    for ix in indexes {
        let Some(hl) = highlights.get(ix) else {
            continue;
        };
        let quote = crate::api::quiet_sanitize_annotation(&hl.quote);
        let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
        let note = crate::api::quiet_sanitize_annotation(&hl.note);
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if quote.is_empty() && note.is_empty() {
            continue;
        }
        if !quote.is_empty() {
            body.push_str(&format!("> {}\n\n", crate::api::quiet_defuse_callout(&quote)));
        }
        if !note.is_empty() {
            body.push_str(&format!("批注：{note}\n\n"));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    format!("**划词高亮与批注（未能原位标注）**\n\n{body}---\n")
}

/// 批量导出结果：部分失败绝不静默当成功，必须给出成功数与首条失败明细。
#[cfg(not(target_family = "wasm"))]
fn summarize_quiet_import(
    ok: usize,
    skipped: usize,
    failed: &[(String, String)],
    target_in: &str,
    multi: bool,
    last_ok: Option<&str>,
) -> std::result::Result<String, String> {
    let failed_count = failed.len();
    if ok == 0 {
        if failed.is_empty() && skipped > 0 {
            return Ok(format!("所选 {skipped} 篇已在 Quiet 中，未重复创建"));
        }
        let detail = failed
            .first()
            .map(|(title, e)| format!("「{title}」：{e}"))
            .unwrap_or_else(|| "导出失败".into());
        return Err(detail);
    }
    let skipped_note = if skipped > 0 {
        format!("，跳过 {skipped} 篇已关联")
    } else {
        String::new()
    };
    if failed_count > 0 {
        let (first_title, first_err) = &failed[0];
        return Err(format!(
            "已导出 {ok} 篇{skipped_note}，{failed_count} 篇失败（首条「{first_title}」：{first_err}）"
        ));
    }
    if multi {
        Ok(format!(
            "已导出 {ok} 篇富文本文档到 Quiet：{target_in}{skipped_note}"
        ))
    } else {
        Ok(format!(
            "已导出到 Quiet：{}{skipped_note}",
            last_ok.unwrap_or_default()
        ))
    }
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 关联文档的 CLI 寻址：路径自带库名前缀时走全局寻址；
/// 隔离测试里路径不带前缀时退回 `--library <库根>`。
pub(crate) fn quiet_doc_cli_args(doc: &QuietDoc) -> (Option<PathBuf>, String) {
    let prefix = format!("{}/", doc.library);
    if doc.library.is_empty() || doc.path.starts_with(&prefix) {
        (None, doc.path.clone())
    } else if !doc.library_path.is_empty() {
        (Some(PathBuf::from(&doc.library_path)), doc.path.clone())
    } else {
        (None, doc.path.clone())
    }
}

/// 版本快照：Quiet 当前正文 + 带回时间与 rev 头的批注清单。
fn compose_quiet_snapshot(markdown: &str, comments: &[quiet_cli::QuietComment]) -> String {
    let mut out = markdown.to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n---\n\n");
    if comments.is_empty() {
        out.push_str("## Quiet 批注（0）\n");
        return out;
    }
    out.push_str(&format!("## Quiet 批注（{}）\n\n", comments.len()));
    for (index, comment) in comments.iter().enumerate() {
        let quote = comment
            .quote
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let author = if comment.author.trim().is_empty() {
            "匿名"
        } else {
            comment.author.trim()
        };
        out.push_str(&format!(
            "{}. **{}** · {} · {}\n",
            index + 1,
            author,
            comment.at,
            comment.status
        ));
        if !quote.is_empty() {
            out.push_str(&format!("   > {quote}\n"));
        }
        for reply in &comment.replies {
            let text = reply.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let author = if reply.author.trim().is_empty() {
                "匿名"
            } else {
                reply.author.trim()
            };
            out.push_str(&format!("   - {author}：{text}\n"));
        }
        out.push('\n');
    }
    out
}

/// 锚不上正文时的兜底汇总（追加到文末，不抢正文标题层级）。
fn quiet_summary_markdown(comments: &[QuietPendingComment]) -> String {
    let mut body = String::new();
    for comment in comments {
        let quote = crate::api::quiet_sanitize_annotation(&comment.quote);
        let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
        let note = crate::api::quiet_sanitize_annotation(&comment.note);
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if quote.is_empty() && note.is_empty() {
            continue;
        }
        if !quote.is_empty() {
            body.push_str(&format!(
                "> {}\n\n",
                crate::api::quiet_defuse_callout(&quote)
            ));
        }
        if !note.is_empty() {
            body.push_str(&format!("批注：{note}\n\n"));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    format!("**批注汇总**\n\n{body}---\n")
}

struct PushOutcome {
    pushed: usize,
    remaining: usize,
    wrote: bool,
    error: Option<String>,
}

/// 把待推批注逐条推到 Quiet：正文块内锚定 → 引用块整块批注 → 文末汇总兜底，绝不丢。
fn push_pending_quiet_comments(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    doc: &QuietDoc,
    enqueue: Vec<QuietPendingComment>,
) -> PushOutcome {
    let _push_guard = QUIET_PUSH_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // 抢到锁后重读最新队列：并发的另一笔推送可能已经推完同一批，避免重复评论。
    let doc = backend
        .item(id)
        .ok()
        .and_then(|item| item.quiet_doc)
        .unwrap_or_else(|| doc.clone());
    let doc = &doc;
    let mut queue: Vec<QuietPendingComment> = doc.pending.clone();
    for comment in enqueue {
        if doc.synced_note_ids.contains(&comment.highlight_id) {
            continue;
        }
        if !queue
            .iter()
            .any(|pending| pending.highlight_id == comment.highlight_id)
        {
            queue.push(comment);
        }
    }
    if queue.is_empty() {
        return PushOutcome {
            pushed: 0,
            remaining: 0,
            wrote: false,
            error: None,
        };
    }
    // 先落盘再调 CLI：进程中途退出也不丢待推批注。
    let persisted = backend
        .quiet_note_result(id, &[], queue.clone(), None)
        .is_ok();
    let (library, path) = quiet_doc_cli_args(doc);
    let library = library.as_deref();
    let blocks = match quiet_cli::list_blocks(bin, &path, library) {
        Ok(blocks) => blocks,
        Err(e) => {
            return PushOutcome {
                pushed: 0,
                remaining: queue.len(),
                wrote: persisted,
                error: Some(e),
            };
        }
    };
    let mut remaining: Vec<QuietPendingComment> = Vec::new();
    let mut fallback: Vec<QuietPendingComment> = Vec::new();
    let mut synced: Vec<String> = Vec::new();
    let mut new_rev: Option<String> = None;
    let mut unsupported = false;
    for comment in queue {
        let quote = comment.quote.trim().to_string();
        let note = comment.note.trim().to_string();
        if quote.is_empty() || note.is_empty() {
            // 空引文/空批注无法推送；标记已处理，避免下次启动反复重试。
            synced.push(comment.highlight_id.clone());
            continue;
        }
        if unsupported {
            fallback.push(comment);
            continue;
        }
        let mut candidates: Vec<&quiet_cli::QuietBlock> = blocks
            .iter()
            .filter(|block| !block.is_quote_root && block.text.contains(&quote))
            .collect();
        candidates.sort_by_key(|block| block.text.chars().count());
        let Some(block) = candidates.first() else {
            fallback.push(comment);
            continue;
        };
        let occurrence = 1;
        match quiet_cli::add_comment(
            bin,
            library,
            &path,
            &block.reference,
            &note,
            &quote,
            occurrence,
            "Fullfold",
        ) {
            Ok(rev) => {
                synced.push(comment.highlight_id.clone());
                if !rev.is_empty() {
                    new_rev = Some(rev);
                }
            }
            Err(e) => {
                if quiet_cli::quote_block_rejects_inline_quote(&e) {
                    match quiet_cli::add_block_comment(
                        bin,
                        library,
                        &path,
                        &block.reference,
                        &note,
                        "Fullfold",
                    ) {
                        Ok(rev) => {
                            synced.push(comment.highlight_id.clone());
                            if !rev.is_empty() {
                                new_rev = Some(rev);
                            }
                        }
                        Err(_) => fallback.push(comment),
                    }
                } else if quiet_cli::comment_unsupported(&e) {
                    unsupported = true;
                    fallback.push(comment);
                } else {
                    remaining.push(comment);
                }
            }
        }
    }
    let mut error: Option<String> = None;
    if !fallback.is_empty() {
        let summary = quiet_summary_markdown(&fallback);
        if summary.trim().is_empty() {
            for comment in fallback {
                synced.push(comment.highlight_id);
            }
        } else {
            match quiet_cli::insert_summary(bin, library, &path, None, &summary) {
                Ok(rev) => {
                    for comment in fallback {
                        synced.push(comment.highlight_id);
                    }
                    if !rev.is_empty() {
                        new_rev = Some(rev);
                    }
                }
                Err(e) => {
                    error = Some(format!("批注汇总写入失败：{e}"));
                    remaining.extend(fallback);
                }
            }
        }
    }
    let pushed = synced.len();
    let wrote = backend
        .quiet_note_result(id, &synced, remaining.clone(), new_rev)
        .is_ok()
        || persisted;
    PushOutcome {
        pushed,
        remaining: remaining.len(),
        wrote,
        error,
    }
}

/// 实时推送入口：先读最新条目（含待推队列），再推。
fn quiet_push_notes(
    backend: &SharedBackend,
    id: &ItemId,
    enqueue: Vec<QuietPendingComment>,
) -> (Option<Item>, usize, usize, Option<String>) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        // CLI 不在：新批注也必须先落盘进待推队列，绝不因启动环境而丢。
        let pending = persist_enqueue(backend, id, &enqueue).unwrap_or(enqueue.len());
        return (None, 0, pending, Some("未检测到 quiet 命令行".into()));
    };
    quiet_push_notes_with_bin(backend, &bin, id, enqueue)
}

/// 把新批注并入条目落盘的待推队列；返回合并后的队列长度。
fn persist_enqueue(
    backend: &SharedBackend,
    id: &ItemId,
    enqueue: &[QuietPendingComment],
) -> Option<usize> {
    let doc = backend.item(id).ok()?.quiet_doc?;
    let mut queue = doc.pending.clone();
    for comment in enqueue {
        if doc.synced_note_ids.contains(&comment.highlight_id)
            || queue
                .iter()
                .any(|pending| pending.highlight_id == comment.highlight_id)
        {
            continue;
        }
        queue.push(comment.clone());
    }
    backend
        .quiet_note_result(id, &[], queue.clone(), None)
        .ok()?;
    Some(queue.len())
}

fn quiet_push_notes_with_bin(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    enqueue: Vec<QuietPendingComment>,
) -> (Option<Item>, usize, usize, Option<String>) {
    let Ok(item) = backend.item(id) else {
        return (None, 0, enqueue.len(), Some("条目读取失败".into()));
    };
    let Some(doc) = item.quiet_doc.clone() else {
        return (Some(item), 0, 0, None);
    };
    let outcome = push_pending_quiet_comments(backend, bin, id, &doc, enqueue);
    let refreshed = if outcome.wrote {
        backend.item(id).ok()
    } else {
        None
    };
    (refreshed, outcome.pushed, outcome.remaining, outcome.error)
}

/// 启动扫描：逐个串行检查已关联文档；变化存版本，顺带重试待推批注。
fn quiet_sync_scan(backend: &SharedBackend, tx: &MsgSink) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        let _ = tx.send(Msg::QuietScanDone {
            error: Some("未检测到 quiet 命令行".into()),
        });
        return;
    };
    quiet_sync_scan_with_bin(backend, tx, &bin);
}

fn quiet_sync_scan_with_bin(backend: &SharedBackend, tx: &MsgSink, bin: &std::path::Path) {
    let linked = match backend.quiet_linked() {
        Ok(linked) => linked,
        Err(e) => {
            let _ = tx.send(Msg::QuietScanDone {
                error: Some(err(e)),
            });
            return;
        }
    };
    for entry in linked {
        let (library, path) = quiet_doc_cli_args(&entry.doc);
        let library = library.as_deref();
        let mut lost = false;
        let mut version = None;
        let mut changed = false;
        match quiet_cli::info(bin, library, &path) {
            Ok(info) => {
                if info.rev != entry.doc.last_rev {
                    if let Ok(markdown) = quiet_cli::read_markdown(bin, library, &path) {
                        let comments =
                            quiet_cli::list_comments(bin, library, &path).unwrap_or_default();
                        let content = compose_quiet_snapshot(&markdown, &comments);
                        if let Ok(saved) = backend.quiet_save_version(
                            &entry.id,
                            &info.rev,
                            &entry.doc.path,
                            now_unix_ms(),
                            &content,
                        ) {
                            version = Some(saved);
                            changed = true;
                        }
                    }
                }
            }
            Err(e) => {
                if quiet_cli::classify_error(&e) == quiet_cli::QuietErrorKind::DocMissing {
                    lost = true;
                }
            }
        }
        let mut pushed = 0usize;
        let mut pending = entry.doc.pending.len();
        if !lost {
            // 推送前重读最新条目：快照落盘可能已改写指针，且要以最新队列为准。
            let fresh = backend.item(&entry.id).ok().and_then(|item| item.quiet_doc);
            if let Some(doc) = fresh.filter(|doc| !doc.pending.is_empty()) {
                let outcome = push_pending_quiet_comments(backend, bin, &entry.id, &doc, Vec::new());
                pushed = outcome.pushed;
                pending = outcome.remaining;
                changed |= outcome.wrote;
            }
        }
        let item = if changed { backend.item(&entry.id).ok() } else { None };
        if let Some(doc) = item.as_ref().and_then(|item| item.quiet_doc.as_ref()) {
            pending = doc.pending.len();
        }
        let _ = tx.send(Msg::QuietSyncItem {
            id: entry.id.clone(),
            lost,
            version,
            pushed,
            pending,
            item,
        });
    }
    let _ = tx.send(Msg::QuietScanDone { error: None });
}

/// 剪藏卡封面是宽横幅，但列表只拿到原比例缩略图；GPUI 的 Cover 在小尺寸下
/// 只画到图片顶部，竖版封面（顶部常是大段白底）就会看起来整块空白。
/// 这里给文章卡 512 缩略图预裁一条居中横幅，原图与其它尺寸保持不动
/// （信息面板预览用 1024 原比例缩略图，完整等比显示，不再裁横带）。
const CARD_ASPECT: f32 = 2.5;
#[cfg(not(target_family = "wasm"))]
fn article_card_cover(backend: &SharedBackend, id: &ItemId, px: u32, path: &PathBuf) -> PathBuf {
    if px != 512 {
        return path.clone();
    }
    let is_article_cover = backend
        .item(id)
        .map(|item| item.kind == ItemKind::Article && item.cover.is_some())
        .unwrap_or(false);
    if !is_article_cover {
        return path.clone();
    }
    let out = path.with_file_name(format!(
        "{}-card512.jpg",
        path.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "cover".into())
    ));
    if out.is_file() {
        return out;
    }
    let Ok(image) = image::open(path) else {
        return path.clone();
    };
    let (w, h) = (image.width(), image.height());
    let Some((top, band_h)) = cover_band(w, h, CARD_ASPECT) else {
        return path.clone();
    };
    let cropped = image.crop_imm(0, top, w, band_h);
    match cropped.save(&out) {
        Ok(()) => out,
        Err(err) => {
            eprintln!("裁剪封面缩略图失败：{err}");
            path.clone()
        }
    }
}

/// 后台执行器：桌面端是常驻后台线程，网页端是主线程内的同步执行器。
#[cfg(not(target_family = "wasm"))]
pub struct Bg {
    tx: Sender<Job>,
    pub rx: async_channel::Receiver<Msg>,
    /// 有新 `Msg` 时收到一次轻量唤醒（容量 1，自动合并）；UI 常驻监听它来重绘。
    pub wake_rx: async_channel::Receiver<()>,
    pub pending: Arc<AtomicUsize>,
    pub shared_backend: Arc<Mutex<Option<SharedBackend>>>,
    pub root: Option<PathBuf>,
}

#[cfg(not(target_family = "wasm"))]
impl Bg {
    pub fn start() -> Self {
        let (job_tx, job_rx) = std::sync::mpsc::channel::<Job>();
        let (msg_tx, msg_rx) = async_channel::unbounded::<Msg>();
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let msg_tx = MsgSink {
            msgs: msg_tx,
            wake: wake_tx,
        };
        let pending = Arc::new(AtomicUsize::new(0));
        let pending2 = pending.clone();
        let shared_backend: Arc<Mutex<Option<SharedBackend>>> = Arc::new(Mutex::new(None));
        let shared2 = shared_backend.clone();
        thread::Builder::new()
            .name("fullfold-bg".into())
            .spawn(move || {
                let mut worker = Worker {
                    backend: None,
                    shared: shared2,
                    tx: msg_tx,
                };
                while let Ok(job) = job_rx.recv() {
                    worker.run(job);
                    pending2.fetch_sub(1, Ordering::Relaxed);
                }
            })
            .expect("启动后台线程失败");
        Self {
            tx: job_tx,
            rx: msg_rx,
            wake_rx,
            pending,
            shared_backend,
            root: None,
        }
    }

    pub fn send(&self, job: Job) {
        self.pending.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(job);
    }

    /// 后台线程（如本地桥转发线程）用的任务发送端；保持 pending 计数一致。
    pub fn forwarder(&self) -> (Sender<Job>, Arc<AtomicUsize>) {
        (self.tx.clone(), self.pending.clone())
    }

    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::Relaxed) > 0
    }

    /// 接收端还有没被 UI 消费的消息：帧回路据此继续出帧，避免「后台已发完、
    /// busy 归零、消息却仍躺在通道里」的 TOCTOU 停帧窗口。
    pub fn has_pending_msgs(&self) -> bool {
        !self.rx.is_empty()
    }
}

/// 网页演示：所有 Job 在主线程内同步执行（内存演示库没有 IO 等待），
/// 消息仍走同一条通道 + 唤醒信号，UI 的收发代码与桌面端完全一致。
#[cfg(target_family = "wasm")]
pub struct Bg {
    worker: std::rc::Rc<std::cell::RefCell<Worker>>,
    pub rx: async_channel::Receiver<Msg>,
    pub wake_rx: async_channel::Receiver<()>,
    pub pending: Arc<AtomicUsize>,
    pub shared_backend: Arc<Mutex<Option<SharedBackend>>>,
    pub root: Option<PathBuf>,
}

#[cfg(target_family = "wasm")]
impl Bg {
    pub fn start() -> Self {
        let (msg_tx, msg_rx) = async_channel::unbounded::<Msg>();
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let tx = MsgSink {
            msgs: msg_tx,
            wake: wake_tx,
        };
        let shared_backend: Arc<Mutex<Option<SharedBackend>>> = Arc::new(Mutex::new(None));
        let worker = std::rc::Rc::new(std::cell::RefCell::new(Worker {
            backend: None,
            shared: shared_backend.clone(),
            tx,
        }));
        Self {
            worker,
            rx: msg_rx,
            wake_rx,
            pending: Arc::new(AtomicUsize::new(0)),
            shared_backend,
            root: None,
        }
    }

    pub fn send(&self, job: Job) {
        self.pending.fetch_add(1, Ordering::Relaxed);
        self.worker.borrow_mut().run(job);
        self.pending.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::Relaxed) > 0
    }

    pub fn has_pending_msgs(&self) -> bool {
        !self.rx.is_empty()
    }
}

/// 网页演示的 Worker：把需要桌面能力的 Job 统一答复为友好提示。
#[cfg(target_family = "wasm")]
impl Worker {
    fn run_web(&mut self, job: &Job) -> bool {
        const WEB_QUIET: &str = "网页演示版不支持导出到 Quiet（演示专注图库与阅读体验）";
        match job {
            Job::Open { .. } => {
                let _ = self
                    .tx
                    .send(Msg::Opened(Err("网页演示版只有内置演示图库".into())));
            }
            Job::RevealInFinder(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice("网页演示版不支持在文件管理器中定位".into()));
            }
            Job::OpenExternal(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice("网页演示版不支持用系统应用打开原图".into()));
            }
            Job::Export { .. } => {
                let _ = self
                    .tx
                    .send(Msg::Notice("网页演示版不支持导出原图".into()));
            }
            Job::OpenPath(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice("网页演示版不支持打开本地文件".into()));
            }
            Job::QuietLoadLibraries => {
                let _ = self
                    .tx
                    .send(Msg::QuietLibraries(Err(WEB_QUIET.into())));
            }
            Job::QuietLoadFolders { library, .. } => {
                let _ = self.tx.send(Msg::QuietFolders {
                    library: library.clone(),
                    result: Err(WEB_QUIET.into()),
                });
            }
            Job::QuietCreateFolder { library, .. } => {
                let _ = self.tx.send(Msg::QuietFolderCreated {
                    library: library.clone(),
                    result: Err(WEB_QUIET.into()),
                });
            }
            Job::QuietCliImport { .. } => {
                let _ = self.tx.send(Msg::QuietCliDone(Err(WEB_QUIET.into())));
            }
            Job::QuietExport { .. } => {
                let _ = self.tx.send(Msg::QuietDone(Err(WEB_QUIET.into())));
            }
            Job::SaveCapture { reply, .. } => {
                let _ = reply.send(Err("网页演示版不支持浏览器扩展捕获".into()));
            }
            _ => return false,
        }
        true
    }
}

/// 在系统文件管理器中定位文件（Windows `explorer /select`；macOS Finder 显示）。
#[cfg(not(target_family = "wasm"))]
fn reveal_in_file_manager(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg("-R").arg(path).status();
    #[cfg(target_os = "windows")]
    let status = Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn()
        .map(|_| ());
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let status = Command::new("xdg-open")
        .arg(path.parent().unwrap_or(path))
        .status();
    let _ = status;
}

#[cfg(not(target_family = "wasm"))]
fn open_url_external(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).status().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .status()
            .map(|_| ())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Command::new("xdg-open").arg(url).status().map(|_| ())
    }
}

#[cfg(not(target_family = "wasm"))]
fn open_path_external(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).status().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .status()
            .map(|_| ())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Command::new("xdg-open").arg(path).status().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::Fullfold;
    use std::sync::Arc;

    #[test]
    fn summary_never_hides_partial_failures() {
        // 全部成功
        let ok = summarize_quiet_import(3, 0, &[], "inbox", true, Some("inbox/a.xml")).unwrap();
        assert_eq!(ok, "已导出 3 篇富文本文档到 Quiet：inbox");

        // 部分失败：不能静默当成功
        let err = summarize_quiet_import(
            2,
            0,
            &[("失败的篇".to_string(), "not_found: [[x]]".to_string())],
            "inbox",
            true,
            Some("inbox/b.xml"),
        )
        .unwrap_err();
        assert!(err.contains("已导出 2 篇，1 篇失败"), "{err}");
        assert!(err.contains("首条「失败的篇」：not_found"), "{err}");

        // 全失败：直接给出原因
        let err = summarize_quiet_import(
            0,
            0,
            &[("甲".to_string(), "坏了".to_string())],
            "inbox",
            true,
            None,
        )
        .unwrap_err();
        assert_eq!(err, "「甲」：坏了");

        // 单篇成功回显真实路径
        let ok = summarize_quiet_import(1, 0, &[], "inbox", false, Some("inbox/标题.xml")).unwrap();
        assert_eq!(ok, "已导出到 Quiet：inbox/标题.xml");

        // 已关联的整批被跳过：不造文档，也不能报成失败。
        let ok = summarize_quiet_import(0, 2, &[], "inbox", true, None).unwrap();
        assert_eq!(ok, "所选 2 篇已在 Quiet 中，未重复创建");
        let mixed = summarize_quiet_import(1, 1, &[], "inbox", true, Some("inbox/x.xml")).unwrap();
        assert_eq!(mixed, "已导出 1 篇富文本文档到 Quiet：inbox，跳过 1 篇已关联");
    }

    #[test]
    fn tall_covers_crop_to_a_center_band() {
        // 1080×1440 竖版封面裁成 2.5:1 横幅（只用于 512 剪藏卡）：保留中间内容，不取顶部白边。
        assert_eq!(cover_band(1080, 1440, 2.5), Some((504, 432)));
        // 比卡片更宽的封面不需要裁；16:9 在 2.5:1 卡里仍要上下各裁一点。
        assert_eq!(cover_band(1920, 700, 2.5), None);
        assert_eq!(cover_band(1920, 1080, 2.5), Some((156, 768)));
        // 极小图不能裁出 0 高度。
        assert_eq!(cover_band(10, 4, 2.5), None);
    }

    #[test]
    fn wake_signal_tracks_unread_messages() {
        let bg = Bg::start();
        // 未打开库时查询会立刻回一条错误消息，不需要任何磁盘图库。
        bg.send(Job::Counts(None));
        let deadline = web_time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if bg.has_pending_msgs() {
                break;
            }
            assert!(
                web_time::Instant::now() < deadline,
                "两秒内应收到后台消息"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // 每条消息都必须伴随唤醒信号；有界(1) 通道会合并重复信号。
        let wake = bg.wake_rx.try_recv();
        assert!(wake.is_ok(), "收到 Msg 后必须唤醒 UI");
        while bg.rx.try_recv().is_ok() {}
        assert!(!bg.has_pending_msgs(), "消费完消息后应回到空闲");
    }

    #[test]
    fn quiet_import_reports_missing_items_without_touching_quiet() {
        // 只喂读不到的条目：不会调用 quiet CLI，也不会碰任何真实 Quiet 库。
        let base = std::env::temp_dir().join(format!(
            "fullfold_bg_quiet_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let backend: SharedBackend = Arc::new(Fullfold::open(&base).unwrap());
        let err = quiet_import(
            &backend,
            std::path::Path::new("quiet-not-a-real-binary"),
            &["item-does-not-exist".to_string()],
            "inbox",
            None,
            true,
            false,
            None,
            None,
            false,
        )
        .unwrap_err();
        assert!(err.contains("item-does-not-exist"), "{err}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
        assert!(!base.exists(), "临时图库应被清掉：{}", base.display());
    }
    fn write_mock_quiet(base: &std::path::Path, old: bool) -> (std::path::PathBuf, std::path::PathBuf) {
        let calls = base.join("calls.log");
        let args_log = base.join("args.log");
        let py = base.join("mock_quiet.py");
        let script = format!(
            r#"import sys, os, json, re, pathlib
import xml.etree.ElementTree as ET
state = pathlib.Path(r'{base}')
args = sys.argv[1:]
with open(r'{args_log}', 'a', encoding='utf-8') as f:
    f.write('\t'.join(args) + '\n')
if '--library' in args:
    i = args.index('--library'); lib = pathlib.Path(args[i+1]).name
    rest = args[:i] + args[i+2:]
    target = rest[rest.index('--in') + 1] if '--in' in rest else ''
    if target:
        print('error: no folder ' + target, file=sys.stderr); sys.exit(1)
    args = rest
cmd = args[0]
if cmd == 'import':
    src = pathlib.Path(args[1]); target = args[args.index('--in') + 1]
    if target == 'fail':
        print('error: import failed by mock', file=sys.stderr); sys.exit(1)
    xml = src.read_text(encoding='utf-8')
    title = re.search(r'<title>(.*?)</title>', xml).group(1)
    dest = state / 'docs' / target
    dest.mkdir(parents=True, exist_ok=True)
    out = dest / (title + '.xml')
    out.write_text(xml, encoding='utf-8')
    root = ET.fromstring('<root>' + xml + '</root>')
    blocks = []
    top = 0
    for child in root:
        if child.tag == 'title':
            continue
        if child.tag == 'blockquote':
            top += 1
            root_ref = '#%d~q%02d' % (top, top)
            blocks.append({{'ref': root_ref, 'text': '', 'kind': 'quote', 'depth': 0}})
            for j, para in enumerate(list(child), 1):
                text = ''.join(para.itertext()).strip()
                if text:
                    blocks.append({{'ref': '%s.%d~c%02d' % (root_ref, j, j), 'text': text, 'kind': para.tag, 'depth': 1}})
            continue
        text = ''.join(child.itertext()).strip()
        if text:
            top += 1
            blocks.append({{'ref': '#%d~b%02d' % (top, top), 'text': text, 'kind': child.tag, 'depth': 0}})
    (state / 'blocks.json').write_text(json.dumps({{'blocks': blocks}}), encoding='utf-8')
    (state / 'doc.txt').write_text(str(out.relative_to(state)), encoding='utf-8')
    print(json.dumps({{'changes': [{{'path': str(out.relative_to(state))}}]}}))
elif cmd == 'blocks':
    data = state / 'blocks.json'
    print(data.read_text(encoding='utf-8') if data.exists() else '{{"blocks": []}}')
elif cmd == 'info':
    if (state / 'missing').exists():
        print(json.dumps({{'error': {{'code': 'not_found', 'message': 'no document "' + args[1] + '"'}}}}), file=sys.stderr)
        sys.exit(3)
    rev_path = state / 'rev.txt'
    rev = rev_path.read_text(encoding='utf-8').strip() if rev_path.exists() else 'rev-a'
    print(json.dumps({{'path': args[1], 'title': 'mock', 'modified': '2026-12-12 22:00', 'size': 10, 'rev': rev}}))
elif cmd == 'read':
    data = state / 'read.md'
    sys.stdout.write(data.read_text(encoding='utf-8') if data.exists() else '# mock\\n')
elif cmd == 'comments':
    data = state / 'comments.json'
    print(data.read_text(encoding='utf-8') if data.exists() else '{{"comments": []}}')
elif cmd == 'comment':
    target = args[1]; ref = target.split('#', 1)[1]
    text = args[2]; quote = args[args.index('--quote') + 1]
    occurrence = int(args[args.index('--occurrence') + 1])
    data = json.loads((state / 'blocks.json').read_text(encoding='utf-8'))
    block = next((b for b in data['blocks'] if b['ref'] == '#' + ref), None)
    if block is None:
        print('error: block not found ' + ref, file=sys.stderr); sys.exit(1)
    count = block['text'].count(quote)
    if count == 0 or occurrence > count:
        print('error: quote not found / occurrence out of range', file=sys.stderr); sys.exit(1)
    with open(r'{calls}', 'a', encoding='utf-8') as f:
        f.write('\t'.join(args) + '\n')
    {comment_fail}
    (state / 'rev.txt').write_text('rev-comment', encoding='utf-8')
    print(json.dumps({{'changes': [{{'path': args[1], 'rev': 'rev-comment'}}]}}))
elif cmd == 'insert':
    if (state / 'insert_fail').exists():
        print('error: insert failed by mock', file=sys.stderr); sys.exit(1)
    # 读原始字节：Windows 英文系统上 sys.stdin 按本地代码页解码，
    # 中文会变成孤立代理字符，再按 UTF-8 写出即报错。
    (state / 'summary.md').write_bytes(sys.stdin.buffer.read())
    (state / 'rev.txt').write_text('rev-insert', encoding='utf-8')
    print(json.dumps({{'changes': [{{'path': args[1], 'rev': 'rev-insert'}}]}}))
elif cmd == 'open':
    pass
else:
    print('unexpected ' + cmd, file=sys.stderr); sys.exit(2)
"#,
            base = base.display().to_string().replace('\\', "\\\\"),
            args_log = args_log.display().to_string().replace('\\', "\\\\"),
            calls = calls.display().to_string().replace('\\', "\\\\"),
            comment_fail = if old { "print('error[usage]: unknown command \"comment\"', file=sys.stderr); sys.exit(1)" } else { "pass" },
        );
        std::fs::write(&py, script).unwrap();
        // 测试跑在三端：Windows 用 .cmd，类 Unix 用带执行位的 .sh。
        #[cfg(windows)]
        let cmd_path = {
            let path = base.join("quiet.cmd");
            std::fs::write(
                &path,
                format!("@echo off\r\npython \"{}\" %*\r\n", py.display()),
            )
            .unwrap();
            path
        };
        #[cfg(unix)]
        let cmd_path = {
            use std::os::unix::fs::PermissionsExt;
            let path = base.join("quiet.sh");
            std::fs::write(
                &path,
                format!("#!/bin/sh\nexec python3 \"{}\" \"$@\"\n", py.display()),
            )
            .unwrap();
            let mut perms = std::fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).unwrap();
            path
        };
        (cmd_path, calls)
    }

    #[test]
    fn xml_title_escapes_all_markup_characters() {
        let xml = replace_xml_title("<title>旧</title><p>x</p>", "A & B <x> \"q\" 'r'");
        assert_eq!(xml, "<title>A &amp; B &lt;x&gt; &quot;q&quot; &apos;r&apos;</title><p>x</p>");
    }

    #[test]
    fn xml_assets_get_unique_names_and_escape_ampersands() {
        let base = std::env::temp_dir().join(format!("ff-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let src = base.join("a&b.png");
        std::fs::write(&src, b"png").unwrap();
        let xml = "<p><img src=\".assets/a&amp;b.png\"/></p>";
        let (first, created) = stage_xml_assets(xml, std::slice::from_ref(&src), &["a&b.png".to_string()], "item1", Some(&base)).unwrap();
        assert_eq!(created.len(), 1);
        assert!(first.contains("src=\".assets/ff-item1-"), "{first}");
        assert!(!first.contains("a&amp;b.png"), "{first}");
        assert!(created[0].is_file());
        // 再导出一次：必须生成新文件，绝不能覆盖上一份文档引用的图片。
        let (second, created2) = stage_xml_assets(xml, std::slice::from_ref(&src), &["a&b.png".to_string()], "item1", Some(&base)).unwrap();
        assert_ne!(created[0], created2[0]);
        assert!(created[0].is_file() && created2[0].is_file());
        assert_ne!(first, second);

        // 缺图必须显式报错并清掉本次已写入的资产。
        let missing = base.join("missing.png");
        let err = stage_xml_assets(xml, std::slice::from_ref(&missing), &["a&b.png".to_string()], "item2", Some(&base)).unwrap_err();
        assert!(err.contains("复制图片资产失败"), "{err}");
        let leftovers = std::fs::read_dir(base.join(".assets")).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().starts_with("ff-item2-")).count();
        assert_eq!(leftovers, 0, "失败后应回滚本次资产");

        // Quiet 不认的格式（TIFF）要转成 PNG 再进 .assets。
        let tiff = base.join("scan.tiff");
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
        img.save_with_format(&tiff, image::ImageFormat::Tiff).unwrap();
        let tiff_xml = "<p><img src=\".assets/scan.tiff\"/></p>";
        let (converted, files) = stage_xml_assets(tiff_xml, std::slice::from_ref(&tiff), &["scan.tiff".to_string()], "item4", Some(&base)).unwrap();
        assert!(converted.contains(".png\""), "{converted}");
        assert_eq!(files[0].extension().and_then(|e| e.to_str()), Some("png"));

        // 只有未引用资产时，即使没有库根也不能误报。
        let (untouched, none) = stage_xml_assets("<p>无图</p>", std::slice::from_ref(&src), &["a&b.png".to_string()], "item3", None).unwrap();
        assert_eq!(untouched, "<p>无图</p>");
        assert!(none.is_empty());

        // 确实引用了本地图却没有库根，必须显式报错。
        let err = stage_xml_assets(xml, std::slice::from_ref(&src), &["a&b.png".to_string()], "item3", None).unwrap_err();
        assert!(err.contains("未找到目标 Quiet 库路径"), "{err}");
        let _ = std::fs::remove_dir_all(&base);
    }

    fn mock_article(backend: &SharedBackend, markdown: &str) -> ItemId {
        use fullfold_core::{CaptureArticle, CaptureKind, CapturePayload, CaptureSource};
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource { url: "https://example.com/hl".into(), title: "高亮集成".into(), ..Default::default() },
            article: Some(CaptureArticle { markdown: markdown.into(), html: "<p>x</p>".into(), ..Default::default() }),
            ..Default::default()
        };
        backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone()
    }

    #[test]
    fn mock_new_quiet_gets_inline_highlights_and_native_comments() {
        let base = std::env::temp_dir().join(format!("ff-mock-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "第一段有 **黄色** 与 绿色 高亮。\n\n第二段有 蓝色 和 粉色，以及 黄色 重复。\n";
        let id = mock_article(&backend, md);
        let mut hls = Vec::new();
        for (n, (quote, color, note)) in [
            ("黄色", "yellow", "黄批注"),
            ("绿色", "green", ""),
            ("蓝色", "blue", "蓝批注"),
            ("粉色", "pink", "粉批注"),
        ].iter().enumerate() {
            let start = md.find(quote).unwrap();
            hls.push(crate::api::Highlight {
                id: format!("hl{n}"), start, end: start + quote.len(),
                quote: quote.to_string(), color: color.to_string(), note: note.to_string(), created_at: 1,
            });
        }
        let start = md.rfind("黄色").unwrap();
        hls.push(crate::api::Highlight { id: "hl5".into(), start, end: start + 6, quote: "黄色".into(), color: "yellow".into(), note: "黄二".into(), created_at: 2 });
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();

        let (bin, calls) = write_mock_quiet(&base, false);
        let msg = quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        assert!(msg.contains("已导出"), "{msg}");
        let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
        assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
        assert!(xml.contains("background-color=\"light-green\""), "{xml}");
        assert!(xml.contains("background-color=\"light-blue\""), "{xml}");
        assert!(xml.contains("background-color=\"light-red\""), "{xml}");
        assert!(!xml.contains("划词高亮与批注"), "{xml}");
        let log = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(log.lines().count(), 4, "纯高亮不应调用 comment：{log}");
        assert!(log.contains("黄批注"), "{log}");
        assert!(log.contains("#3~b03\t黄二\t--quote\t黄色\t--occurrence\t1"), "跨块同词应各按块内 occurrence=1：{log}");
        assert!(!base.join("summary.md").exists(), "全部挂上时不应写文首汇总");

        // 关闭「包含高亮批注」：正文零 span、零 comment、零汇总。
        // 已关联条目再次导出会被跳过（不重复建档），先解除关联以验证导出开关本身。
        backend.quiet_unlink(&id).unwrap();
        let _ = std::fs::remove_file(&calls);
        let _ = std::fs::remove_file(base.join("summary.md"));
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, false, false, Some(&base), None, false).unwrap();
        let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
        assert!(!xml.contains("background-color="), "关开关后不应有高亮：{xml}");
        assert!(!calls.exists(), "关开关后不应调用 comment");
        assert!(!base.join("summary.md").exists(), "关开关后不应写汇总");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mock_comments_use_block_and_occurrence_for_cross_block_and_repeats() {
        let base = std::env::temp_dir().join(format!("ff-mock-blocks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        // 标题、两个正文段都出现同一个词：批注必须落在各自正文块，标题不挂。
        let md = "# 同词\n\n同词 第一段。\n\n同词 第二段。\n";
        let id = mock_article(&backend, md);
        let first = md.find("同词 第一段").unwrap();
        let second = md.find("同词 第二段").unwrap();
        let hls = vec![
            crate::api::Highlight { id: "hl2".into(), start: second, end: second + "同词".len(), quote: "同词".into(), color: "blue".into(), note: "第二段批注".into(), created_at: 2 },
            crate::api::Highlight { id: "hl1".into(), start: first, end: first + "同词".len(), quote: "同词".into(), color: "yellow".into(), note: "第一段批注".into(), created_at: 1 },
        ];
        backend.patch(&id, &Patch { title: Some("同词".into()), highlights: Some(hls), ..Default::default() }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        // B1：target_in 带库名前缀，生产路径不得传 --library。
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "doc/00-inbox", None, true, false, Some(&base), None, false).unwrap();
        let args = std::fs::read_to_string(base.join("args.log")).unwrap();
        assert!(!args.contains("--library"), "生产导出不能传 --library：{args}");
        assert!(args.contains("--in\tdoc/00-inbox") || args.contains("--in doc/00-inbox"), "{args}");
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains("第一段批注") && log.contains("#2~b02"), "第一段应挂首个正文块：{log}");
        assert!(log.contains("第二段批注") && log.contains("#3~b03"), "第二段应挂第二个正文块：{log}");
        assert!(!log.contains("#1~q01"), "元信息/标题块不能挂批注：{log}");
        assert_eq!(log.lines().filter(|l| l.contains("--occurrence\t1")).count(), 2, "每块内都是第 1 次：{log}");

        // 同一块内先纯高亮、后带批注：批注必须用 occurrence=2。
        let md2 = "先 同词 再 同词 收尾\n";
        let id2 = mock_article(&backend, md2);
        let a = md2.find("同词").unwrap();
        let b = md2.rfind("同词").unwrap();
        backend.patch(&id2, &Patch { highlights: Some(vec![
            crate::api::Highlight { id: "p".into(), start: a, end: a + 6, quote: "同词".into(), color: "green".into(), note: String::new(), created_at: 1 },
            crate::api::Highlight { id: "n".into(), start: b, end: b + 6, quote: "同词".into(), color: "pink".into(), note: "第二次批注".into(), created_at: 2 },
        ]), ..Default::default() }).unwrap();
        let _ = std::fs::remove_file(&calls);
        quiet_import(&backend, &bin, std::slice::from_ref(&id2), "doc", None, true, false, Some(&base), None, false).unwrap();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains("第二次批注"), "{log}");
        assert!(log.contains("--occurrence\t2"), "同块内第二次应 occurrence=2：{log}");
        assert_eq!(log.lines().count(), 1, "纯高亮不应建批注：{log}");

        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    fn mock_block_ref(base: &std::path::Path, needle: &str) -> String {
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(base.join("blocks.json")).unwrap()).unwrap();
        value["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|b| b["text"].as_str().unwrap_or("").contains(needle))
            .unwrap()["ref"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn long_title_inside_later_body_does_not_skip_earlier_comments() {
        let base = std::env::temp_dir().join(format!("ff-mock-title-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let title = "这是一个超过八个字的标题";
        let md = "前段 批注甲。\n\n后段 这是一个超过八个字的标题 出现。\n\n尾段 批注乙。\n";
        let id = mock_article(&backend, md);
        let a = md.find("批注甲").unwrap();
        let b = md.find("批注乙").unwrap();
        backend.patch(&id, &Patch {
            title: Some(title.into()),
            highlights: Some(vec![
                crate::api::Highlight { id: "a".into(), start: a, end: a + 9, quote: "批注甲".into(), color: "yellow".into(), note: "甲".into(), created_at: 1 },
                crate::api::Highlight { id: "b".into(), start: b, end: b + 9, quote: "批注乙".into(), color: "blue".into(), note: "乙".into(), created_at: 2 },
            ]),
            ..Default::default()
        }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains(&mock_block_ref(&base, "前段 批注甲")), "前段批注被标题跳过：{log}");
        assert!(log.contains(&mock_block_ref(&base, "尾段 批注乙")), "尾段批注缺失：{log}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn note_exact_body_sentence_does_not_steal_comment() {
        let base = std::env::temp_dir().join(format!("ff-mock-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "正文 完全相同的短句\n";
        let id = mock_article(&backend, md);
        let start = md.find("完全相同的短句").unwrap();
        backend.patch(&id, &Patch {
            note: Some("正文 完全相同的短句".into()),
            highlights: Some(vec![crate::api::Highlight { id: "h".into(), start, end: start + 21, quote: "完全相同的短句".into(), color: "green".into(), note: "应挂正文".into(), created_at: 1 }]),
            ..Default::default()
        }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains(&mock_block_ref(&base, "正文 完全相同的短句")), "备注同句劫持了正文批注：{log}");
        assert!(!base.join("summary.md").exists(), "{log}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn occurrence_is_exact_for_first_of_repeated_word_late_in_block() {
        let base = std::env::temp_dir().join(format!("ff-mock-occ-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "这是一段很长很长的前文，用来把第一个同词推到段落后半段，再补一些字。第一次 同词，结尾 同词。\n";
        let id = mock_article(&backend, md);
        let first = md.find("同词").unwrap();
        let hls = vec![crate::api::Highlight { id: "h".into(), start: first, end: first + 6, quote: "同词".into(), color: "yellow".into(), note: "第一次批注".into(), created_at: 1 }];
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains("--occurrence\t1"), "段内第一次必须 occurrence=1：{log}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn soft_break_paragraph_still_matches_quiet_block() {
        let base = std::env::temp_dir().join(format!("ff-mock-soft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "第一行\n第二行 软换行词\n";
        let id = mock_article(&backend, md);
        let start = md.find("第二行").unwrap();
        let hls = vec![crate::api::Highlight { id: "h".into(), start, end: start + "第二行 软换行词".len(), quote: "第二行 软换行词".into(), color: "green".into(), note: "软换行批注".into(), created_at: 1 }];
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains("软换行批注"), "软换行段落应原位挂上：{log}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn short_body_paragraph_is_not_hijacked_by_meta_or_note() {
        let base = std::env::temp_dir().join(format!("ff-mock-short-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "三字词\n";
        let id = mock_article(&backend, md);
        let start = md.find("三字词").unwrap();
        backend.patch(&id, &Patch {
            note: Some("备注里有 三字词".into()),
            highlights: Some(vec![crate::api::Highlight { id: "h".into(), start, end: start + 9, quote: "三字词".into(), color: "blue".into(), note: "正文批注".into(), created_at: 1 }]),
            ..Default::default()
        }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        let blocks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(base.join("blocks.json")).unwrap()).unwrap();
        let body_ref = blocks["blocks"].as_array().unwrap().iter().find(|b| b["text"] == "三字词").unwrap()["ref"].as_str().unwrap().to_string();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains(&body_ref), "应挂正文块 {body_ref}，实际：{log}");
        assert!(!base.join("summary.md").exists(), "正文短段不应降级：{log}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn heading_and_code_highlights_fall_back_instead_of_cross_block_attach() {
        for (label, md, quote_at) in [
            ("heading", "# 章节 同词\n\n同词 正文。\n", "# 章节 同词"),
            ("code", "```\n同词\n```\n\n同词 正文。\n", "同词\n```"),
        ] {
            let base = std::env::temp_dir().join(format!("ff-mock-blocked-{}-{}", label, std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(&base).unwrap();
            let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
            let id = mock_article(&backend, md);
            let start = md.find(quote_at).unwrap();
            backend.patch(&id, &Patch { highlights: Some(vec![crate::api::Highlight { id: "h".into(), start, end: start + quote_at.len(), quote: "同词".into(), color: "pink".into(), note: "不该挂正文".into(), created_at: 1 }]), ..Default::default() }).unwrap();
            let (bin, calls) = write_mock_quiet(&base, false);
            quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
            assert!(!calls.exists(), "{label} 内划词不应挂到正文：{}", std::fs::read_to_string(&calls).unwrap_or_default());
            let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
            assert!(summary.contains("不该挂正文"), "{label} 应进兜底：{summary}");
            drop(backend);
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    #[test]
    fn mock_library_and_prefixed_target_conflict_is_rejected() {
        let base = std::env::temp_dir().join(format!("ff-mock-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "正文 同词。\n";
        let id = mock_article(&backend, md);
        let start = md.find("同词").unwrap();
        backend.patch(&id, &Patch { highlights: Some(vec![crate::api::Highlight { id: "h".into(), start, end: start + 6, quote: "同词".into(), color: "yellow".into(), note: "批注".into(), created_at: 1 }]), ..Default::default() }).unwrap();
        let (bin, _calls) = write_mock_quiet(&base, false);
        // 仅测试 helper 传 --library；带库名前缀的 target 必须被 Quiet 拒绝（B1）。
        let err = quiet_import(&backend, &bin, std::slice::from_ref(&id), "doc/00-inbox", None, true, false, Some(&base), Some(&base), false).unwrap_err();
        assert!(err.contains("no folder") || err.contains("找不到"), "{err}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mock_old_quiet_keeps_highlights_and_falls_back_summary() {
        let base = std::env::temp_dir().join(format!("ff-mock-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "第一段有 黄色 高亮。\n\n第二段有 粉色 高亮。\n";
        let id = mock_article(&backend, md);
        let mut hls = Vec::new();
        for (n, (quote, color, note)) in [("黄色", "yellow", "旧版批注"), ("粉色", "pink", "")].iter().enumerate() {
            let start = md.find(quote).unwrap();
            hls.push(crate::api::Highlight { id: format!("hl{n}"), start, end: start + quote.len(), quote: (*quote).into(), color: (*color).into(), note: (*note).into(), created_at: 1 });
        }
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();

        let (bin, calls) = write_mock_quiet(&base, true);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
        assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
        assert!(xml.contains("background-color=\"light-red\""), "{xml}");
        assert!(std::fs::read_to_string(&calls).unwrap().contains("旧版批注"));
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
        assert!(summary.contains("黄色"), "{summary}");
        assert!(summary.contains("旧版批注"), "{summary}");
        assert!(!summary.contains("粉色"), "纯高亮已原位落色，不应再进汇总：{summary}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mock_unplaceable_quote_only_falls_back_itself() {
        let base = std::env::temp_dir().join(format!("ff-mock-cross-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "第一段有 黄色 高亮。\n\n跨段落 引文 在这里。\n";
        let id = mock_article(&backend, md);
        let cross_start = md.find("高亮").unwrap();
        let cross_end = md.find("引文").unwrap() + "引文".len();
        let mut hls = Vec::new();
        let yellow = md.find("黄色").unwrap();
        hls.push(crate::api::Highlight { id: "hl0".into(), start: yellow, end: yellow + "黄色".len(), quote: "黄色".into(), color: "yellow".into(), note: "能挂上".into(), created_at: 1 });
        hls.push(crate::api::Highlight { id: "hl1".into(), start: cross_start, end: cross_end, quote: "高亮。\n\n跨段落 引文".into(), color: "blue".into(), note: "挂不上".into(), created_at: 2 });
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains("能挂上"), "{log}");
        assert!(!log.contains("挂不上"), "定位不到的词不应硬挂：{log}");
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
        assert!(summary.contains("跨段落 引文"), "{summary}");
        assert!(summary.contains("挂不上"), "{summary}");
        assert!(!summary.contains("能挂上"), "已挂上的不应重复进汇总：{summary}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }


    #[test]
    fn failed_xml_import_rolls_back_staged_assets() {
        let base = std::env::temp_dir().join(format!("ff-rollback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "正文 ![图](files/inline/pic.png)\n";
        let id = mock_article(&backend, md);
        let item_dir = {
            let mut p = backend.original_path(&id).unwrap();
            while let Some(parent) = p.parent() {
                if parent.join("item.json").is_file() { break; }
                p = parent.to_path_buf();
            }
            p.parent().unwrap().to_path_buf()
        };
        std::fs::create_dir_all(item_dir.join("files/inline")).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(item_dir.join("files/inline/pic.png"), png.into_inner()).unwrap();
        let (bin, _calls) = write_mock_quiet(&base, false);
        let err = quiet_import(&backend, &bin, std::slice::from_ref(&id), "fail", None, true, false, Some(&base), None, false).unwrap_err();
        assert!(err.contains("import failed"), "{err}");
        let assets = base.join(".assets");
        let leftovers: Vec<_> = std::fs::read_dir(&assets).map(|entries| entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("ff-")).collect()).unwrap_or_default();
        assert!(leftovers.is_empty(), "导入失败后资产必须回滚：{leftovers:?}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 手动跑的真实 quiet 0.2.3 隔离库 E2E：不传 `--library`，target 带库名前缀。
    /// 设置隔离 APPDATA 后用 wrapper 注册库，绝不触碰用户正式库。
    #[test]
    #[ignore = "需要本机 quiet 且会创建隔离 APPDATA，按需手动运行"]
    fn real_quiet_prefixed_target_with_isolated_folders() {
        use fullfold_core::{
            CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
        };
        let Some(quiet) = quiet_cli::find_quiet_bin() else {
            return;
        };
        let base = std::env::temp_dir().join("ffqa-e2e");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("appdata")).unwrap();
        std::fs::create_dir_all(base.join("local")).unwrap();
        std::fs::create_dir_all(base.join("lib/.quiet")).unwrap();
        let wrapper = base.join("quiet-isolated.cmd");
        std::fs::write(
            &wrapper,
            format!(
                "@echo off\r\nset \"QUIET_MD_HOME={}\"\r\n\"{}\" %*\r\n",
                base.join("lib").display(),
                quiet.display()
            ),
        )
        .unwrap();
        let mk = Command::new(&wrapper)
            .args(["mkdir", "00-inbox", "--in", "lib"])
            .status()
            .unwrap();
        assert!(mk.success(), "隔离库子目录创建失败");
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "# 真实标题\n\n开头 **粗体跨** 与 \"引号\" &copy; 实体。\n\n![图](files/inline/pic.png)\n";
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: "https://example.com/real".into(),
                title: "真实标题".into(),
                author: Some("作者乙".into()),
                published_at: Some("2026-12-02".into()),
                ..Default::default()
            },
            article: Some(CaptureArticle { markdown: md.into(), html: String::new(), ..Default::default() }),
            ..Default::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
        let id = report.items[0].clone();
        let item_dir = {
            let mut p = backend.original_path(&id).unwrap();
            while let Some(parent) = p.parent() {
                if parent.join("item.json").is_file() { break; }
                p = parent.to_path_buf();
            }
            p.parent().unwrap().to_path_buf()
        };
        std::fs::create_dir_all(item_dir.join("files/inline")).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(item_dir.join("files/inline/pic.png"), png.into_inner()).unwrap();
        let start = md.find("开头").unwrap();
        let entity = md.find("实体").unwrap();
        let mut hls = vec![
            Highlight { id: "hl1".into(), start, end: entity, quote: "开头 粗体跨 与 \"引号\" ©".into(), color: "yellow".into(), note: "真实批注 [[不存在]]".into(), created_at: 1 },
        ];
        hls.push(Highlight { id: "hl2".into(), start: entity, end: entity + "实体".len(), quote: "实体".into(), color: "pink".into(), note: String::new(), created_at: 2 });
        backend.patch(&id, &fullfold_core::Patch { note: Some("真实备注".into()), tags: Some(vec!["标签".into()]), highlights: Some(hls), ..Default::default() }).unwrap();
        let evidence = std::env::temp_dir()
            .join("fullfold-evidence")
            .join("quiet-annotations");
        let evidence = evidence.as_path();
        std::fs::create_dir_all(evidence).unwrap();
        let export = backend.export_quiet_docxml(&id, true).unwrap();
        std::fs::write(evidence.join("rich-real-fullfold.xml"), &export.xml).unwrap();

        let msg = quiet_import(&backend, &wrapper, std::slice::from_ref(&id), "lib/00-inbox", None, true, false, Some(&base.join("lib")), None, false).unwrap();
        assert!(msg.contains("已导出"), "{msg}");
        let doc = base.join("lib/00-inbox/真实标题.xml");
        assert!(doc.is_file(), "真实导入应生成文档：{}", doc.display());
        let xml = std::fs::read_to_string(&doc).unwrap();
        assert!(!xml.contains("<h1>真实标题</h1>"), "标题重复：{xml}");
        assert!(xml.contains("作者：作者乙"), "{xml}");
        assert!(xml.contains("备注"), "{xml}");
        assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
        assert!(xml.contains("background-color=\"light-red\""), "{xml}");
        assert!(xml.contains("&quot;引号&quot;") || xml.contains("\"引号\""), "{xml}");
        assert!(xml.contains("©"), "{xml}");
        assert!(xml.contains(".assets/"), "图片资产应落盘：{xml}");
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap_or_default();
        let _ = summary;
        let blocks = quiet_cli::list_blocks(&wrapper, "lib/00-inbox/真实标题.xml", None).unwrap();
        assert!(blocks.iter().any(|b| b.text.contains("未能原位标注")), "旧版应写兜底汇总：{blocks:?}");
        std::fs::copy(&doc, evidence.join("rich-real-imported.xml")).unwrap();
        std::fs::write(
            evidence.join("rich-real-blocks.txt"),
            blocks.iter().map(|b| format!("{}\t{}", b.reference, b.text)).collect::<Vec<_>>().join("\n"),
        ).unwrap();
        let assets: Vec<String> = std::fs::read_dir(base.join("lib/.assets")).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
        std::fs::write(evidence.join("rich-real-assets.txt"), assets.join("\n")).unwrap();
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 隔离 mock quiet：建库 → 剪藏 → 导出（自动关联）→ 返回 (base, bin, backend, id)。
    fn mock_linked_article(tag: &str, old: bool) -> (std::path::PathBuf, std::path::PathBuf, SharedBackend, ItemId) {
        let base = std::env::temp_dir().join(format!("ff-quiet-sync-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let id = mock_article(&backend, "第一段有 黄色 高亮。\n\n第二段 蓝色。\n");
        let (bin, _calls) = write_mock_quiet(&base, old);
        let msg = quiet_import(
            &backend,
            &bin,
            std::slice::from_ref(&id),
            "inbox",
            None,
            false,
            false,
            Some(&base),
            None,
            false,
        )
        .unwrap();
        assert!(msg.contains("已导出"), "{msg}");
        let doc = backend.item(&id).unwrap().quiet_doc.expect("导出后应自动建立关联");
        assert_eq!(doc.last_rev, "rev-a", "关联指针应取真实提交 rev");
        assert!(doc.path.ends_with(".xml"), "{}", doc.path);
        (base, bin, backend, id)
    }

    /// 在条目上挂一条真实存在的高亮（推送队列按高亮 ID 记账，必须有对应高亮）。
    fn add_note_highlight(backend: &SharedBackend, id: &ItemId, hl_id: &str, note: &str) {
        let md = "第一段有 黄色 高亮。\n\n第二段 蓝色。\n";
        let start = md.find("黄色").unwrap();
        let mut list = backend.item(id).unwrap().highlights;
        list.push(Highlight {
            id: hl_id.into(),
            start,
            end: start + "黄色".len(),
            quote: "黄色".into(),
            color: "yellow".into(),
            note: note.into(),
            created_at: 1,
        });
        backend
            .patch(
                id,
                &fullfold_core::Patch {
                    highlights: Some(list),
                    ..Default::default()
                },
            )
            .unwrap();
    }

    #[test]
    fn quiet_export_auto_links_article_once() {
        let (base, bin, backend, id) = mock_linked_article("link", false);
        // 已关联文章再次导出：跳过，不新建文档。
        let msg = quiet_import(
            &backend,
            &bin,
            std::slice::from_ref(&id),
            "inbox",
            None,
            false,
            false,
            Some(&base),
            None,
            false,
        )
        .unwrap();
        assert!(msg.contains("已在 Quiet 中"), "{msg}");
        let docs = std::fs::read_dir(base.join("docs/inbox")).unwrap().count();
        assert_eq!(docs, 1, "不应重复创建 Quiet 文档");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn quiet_relink_creates_new_doc_and_rebinds_lost_pointer() {
        let (base, bin, backend, id) = mock_linked_article("relink", false);
        let old_path = backend.item(&id).unwrap().quiet_doc.unwrap().path;
        // 失联后的「重新关联」：跳过逻辑必须让路，新建文档并覆盖旧指针。
        let msg = quiet_import(
            &backend,
            &bin,
            std::slice::from_ref(&id),
            "inbox",
            Some("重关联标题"),
            false,
            false,
            Some(&base),
            None,
            true,
        )
        .unwrap();
        assert!(msg.contains("已导出"), "{msg}");
        let doc = backend.item(&id).unwrap().quiet_doc.expect("重关联后仍应保持关联");
        assert!(doc.path.ends_with("重关联标题.xml"), "{}", doc.path);
        assert_ne!(doc.path, old_path, "指针应指向新文档");
        let docs = std::fs::read_dir(base.join("docs/inbox")).unwrap().count();
        assert_eq!(docs, 2, "重关联应新建文档");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn quiet_push_anchors_quote_and_falls_back_to_summary() {
        let (base, bin, backend, id) = mock_linked_article("push", false);
        add_note_highlight(&backend, &id, "hl_new_1", "第一条新批注");
        add_note_highlight(&backend, &id, "hl_new_2", "第二条批注");
        // 1) 正文里有这个词：原位挂批注，rev 指针推进到 Quiet 的新 rev。
        let first = QuietPendingComment {
            highlight_id: "hl_new_1".into(),
            quote: "黄色".into(),
            note: "第一条新批注".into(),
            created_at: 1,
        };
        let (item, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![first]);
        assert!(error.is_none(), "{error:?}");
        assert_eq!((pushed, pending), (1, 0));
        assert!(item.is_some(), "推送成功后应回传刷新条目");
        let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
        assert!(doc.synced_note_ids.contains(&"hl_new_1".to_string()));
        assert!(doc.pending.is_empty());
        assert_eq!(doc.last_rev, "rev-comment");
        let calls = std::fs::read_to_string(base.join("calls.log")).unwrap_or_default();
        assert!(calls.contains("comment"), "应调用 Quiet comment：{calls}");
        assert!(calls.contains("--quote\t黄色"), "应带 quote 锚定：{calls}");
        assert!(calls.contains("--occurrence\t1"), "{calls}");
        // 真 CLI 只在 --json 下输出 changes[].rev；缺它会静默丢掉 rev 推进。
        assert!(calls.contains("--json"), "comment 必须带 --json：{calls}");

        // 2) 锚不上：兜底写文末「批注汇总」，仍算推成功、绝不留待推队列。
        let second = QuietPendingComment {
            highlight_id: "hl_new_2".into(),
            quote: "不存在的词".into(),
            note: "第二条批注".into(),
            created_at: 2,
        };
        let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![second]);
        assert!(error.is_none(), "{error:?}");
        assert_eq!((pushed, pending), (1, 0));
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
        assert!(summary.contains("批注汇总"), "{summary}");
        assert!(summary.contains("不存在的词") && summary.contains("第二条批注"), "{summary}");
        let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
        assert!(doc.synced_note_ids.contains(&"hl_new_2".to_string()));
        assert!(doc.pending.is_empty());
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn quiet_push_keeps_queue_when_cli_fails() {
        let (base, _bin, backend, id) = mock_linked_article("push-fail", false);
        let comment = QuietPendingComment {
            highlight_id: "hl_keep".into(),
            quote: "黄色".into(),
            note: "绝不能丢".into(),
            created_at: 1,
        };
        // 可执行文件不存在：list_blocks 失败，批注必须留在待推队列等下次启动重试。
        let missing_bin = base.join("no-such-quiet");
        let (_, pushed, pending, error) =
            quiet_push_notes_with_bin(&backend, &missing_bin, &id, vec![comment]);
        assert!(error.is_some(), "CLI 不可用应报错");
        assert_eq!(pushed, 0);
        assert_eq!(pending, 1);
        let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
        assert_eq!(doc.pending.len(), 1, "失败批注必须留在待推队列");
        assert_eq!(doc.pending[0].highlight_id, "hl_keep");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn quiet_old_cli_falls_back_to_summary_without_losing_notes() {
        let (base, bin, backend, id) = mock_linked_article("old", true);
        add_note_highlight(&backend, &id, "hl_old", "旧版也要落上");
        let comment = QuietPendingComment {
            highlight_id: "hl_old".into(),
            quote: "黄色".into(),
            note: "旧版也要落上".into(),
            created_at: 1,
        };
        let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![comment]);
        assert!(error.is_none(), "{error:?}");
        assert_eq!((pushed, pending), (1, 0));
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
        assert!(summary.contains("旧版也要落上"), "{summary}");
        let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
        assert!(doc.synced_note_ids.contains(&"hl_old".to_string()));
        assert!(doc.pending.is_empty());
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn export_fallback_failure_queues_notes_instead_of_losing() {
        let base = std::env::temp_dir().join(format!("ff-quiet-sync-expfail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let id = mock_article(&backend, "第一段有 黄色 高亮。\n\n第二段 蓝色。\n");
        add_note_highlight(&backend, &id, "hl_lost", "导出兜底失败也不能丢");
        let (bin, _calls) = write_mock_quiet(&base, true);
        std::fs::write(base.join("insert_fail"), "1").unwrap();
        let err = quiet_import(
            &backend,
            &bin,
            std::slice::from_ref(&id),
            "inbox",
            None,
            true,
            false,
            Some(&base),
            None,
            false,
        )
        .unwrap_err();
        assert!(err.contains("批注兜底写入失败"), "{err}");
        let doc = backend.item(&id).unwrap().quiet_doc.expect("导入成功应已关联");
        assert!(
            doc.pending.iter().any(|p| p.highlight_id == "hl_lost"),
            "兜底失败的高亮批注必须进待推队列：{:?}",
            doc.pending
        );
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    fn drain_scan_msgs(rx: &async_channel::Receiver<Msg>) -> Vec<Msg> {
        let mut out = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            out.push(msg);
        }
        out
    }

    fn scan_with(backend: &SharedBackend, bin: &std::path::Path) -> Vec<Msg> {
        let (msg_tx, msg_rx) = async_channel::unbounded::<Msg>();
        let (wake_tx, _wake_rx) = async_channel::bounded::<()>(1);
        let sink = MsgSink {
            msgs: msg_tx,
            wake: wake_tx,
        };
        quiet_sync_scan_with_bin(backend, &sink, bin);
        drain_scan_msgs(&msg_rx)
    }

    #[test]
    fn quiet_scan_saves_changed_doc_and_retries_pending_notes() {
        let (base, bin, backend, id) = mock_linked_article("scan", false);
        // 模拟用户在 Quiet 改正文 + 留一条批注。
        std::fs::write(base.join("rev.txt"), "rev-b").unwrap();
        std::fs::write(base.join("read.md"), "# 新正文\n\n正文已被用户改过。\n").unwrap();
        std::fs::write(
            base.join("comments.json"),
            r#"{"comments":[{"id":"c1","status":"open","quote":"新正文","author":"Alice","at":"2026-12-12T10:00:00Z","replies":[{"author":"Alice","at":"2026-12-12T10:00:00Z","text":"这里的批注内容"}]}]}"#,
        )
        .unwrap();
        // 待推队列里留一条：启动扫描应顺带重试并推掉。
        backend
            .quiet_note_result(
                &id,
                &[],
                vec![QuietPendingComment {
                    highlight_id: "hl_pending".into(),
                    quote: "黄色".into(),
                    note: "下次启动重推".into(),
                    created_at: 3,
                }],
                None,
            )
            .unwrap();

        let msgs = scan_with(&backend, &bin);
        let mut saw_item = false;
        let mut done = false;
        for msg in msgs {
            match msg {
                Msg::QuietSyncItem {
                    id: got,
                    lost,
                    version,
                    pushed,
                    pending,
                    item,
                } => {
                    assert_eq!(got, id);
                    assert!(!lost, "文档存在时不能标记失联");
                    let version = version.expect("rev 变化应保存版本");
                    assert_eq!(version.rev, "rev-b");
                    assert_eq!(pushed, 1, "待推批注应在扫描时补推");
                    assert_eq!(pending, 0);
                    let snapshot = backend.quiet_version_read(&id, &version.file).unwrap();
                    assert!(snapshot.contains("正文已被用户改过"), "{snapshot}");
                    assert!(snapshot.contains("这里的批注内容"), "批注清单要进快照：{snapshot}");
                    let item = item.expect("有变化应回传刷新条目");
                    // 快照后补推批注会再次推进 rev；指针停在 Quiet 最新 rev。
                    assert_eq!(item.quiet_doc.unwrap().last_rev, "rev-comment");
                    saw_item = true;
                }
                Msg::QuietScanDone { error } => {
                    assert!(error.is_none(), "{error:?}");
                    done = true;
                }
                _ => {}
            }
        }
        assert!(saw_item && done, "扫描应报告单项结果与完成");

        // 自己推送批注推进的 rev 已回写指针：再次启动不得重复存档（防自触发循环）。
        let msgs = scan_with(&backend, &bin);
        let repeat_versions: Vec<bool> = msgs
            .iter()
            .filter_map(|msg| match msg {
                Msg::QuietSyncItem { version, .. } => Some(version.is_some()),
                _ => None,
            })
            .collect();
        assert!(
            repeat_versions.iter().all(|saved| !saved),
            "无外部修改时不应重复快照：{repeat_versions:?}"
        );
        assert_eq!(backend.quiet_versions(&id).unwrap().len(), 1);

        // 文档被删：同一扫描标记失联，不崩、不建新版本。
        std::fs::write(base.join("missing"), "1").unwrap();
        let msgs = scan_with(&backend, &bin);
        let lost = msgs.iter().find_map(|msg| match msg {
            Msg::QuietSyncItem { lost, .. } => Some(*lost),
            _ => None,
        });
        assert_eq!(lost, Some(true));
        assert_eq!(backend.quiet_versions(&id).unwrap().len(), 1, "失联后不再新建版本");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }
}

