//! 后台线程：所有 backend 调用（含库打开、原图导出、Finder 定位、系统打开）都走这里，UI 只收发消息。

use std::path::PathBuf;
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

#[doc(hidden)]
pub mod quiet_sync;
#[cfg(not(target_family = "wasm"))]
pub(crate) use quiet_sync::quiet_doc_cli_args;
#[cfg(not(target_family = "wasm"))]
use quiet_sync::{quiet_import, quiet_push_notes, quiet_sync_scan, stage_xml_assets};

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
                        if let Err(e) = crate::platform::shell::reveal_in_file_manager(&path) {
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
                        if let Err(e) = crate::platform::shell::open_path(&path) {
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
                if let Err(e) = crate::platform::shell::open_url(&url) {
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
                if let Err(e) = crate::platform::shell::open_path(&path) {
                    let _ = self.tx.send(Msg::Notice(format!("无法打开文件：{e}")));
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::RevealPath { path } => {
                let _ = crate::platform::shell::reveal_in_file_manager(&path);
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


#[cfg(test)]
mod tests {
    use super::*;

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

}
