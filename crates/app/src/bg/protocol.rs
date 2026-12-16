//! Background job and message protocol.

use super::*;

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

/// Apple 照片按需预览 / 原件导出的结果。
#[derive(Debug, Clone)]
pub enum AppleFetchOutcome {
    /// 成功写入本地缓存文件。
    Ready(PathBuf),
    /// 原件只在 iCloud 云端，当前未联网或未下载。
    CloudOnly,
    /// 其它失败原因。
    Failed(String),
}

/// 一条待导入本地图库的 Apple 照片/视频。
#[derive(Debug, Clone)]
pub struct AppleImportItem {
    pub local_id: String,
    pub filename: String,
    pub is_video: bool,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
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
        /// 批量导入取消旗标：每个文件之间检查，取消后已导入的保留。
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    },
    /// 统计可删重建缓存占用（设置 → 存储与数据）。
    CacheUsage,
    /// 一键清理缩略图缓存。
    ClearCache,
    Thumb {
        id: ItemId,
        px: u32,
    },
    OriginalForPreview(ItemId),
    OriginalForDrag(ItemId, async_channel::Sender<Option<PathBuf>>),
    CopyItems(Vec<ItemId>),
    RevealInFinder(ItemId),
    OpenExternal(ItemId),
    /// 使用系统播放器打开条目的视频文件。
    OpenVideo(ItemId),
    Export {
        ids: Vec<ItemId>,
        dest_dir: PathBuf,
    },
    /// 文章卡临时元数据：读 item.json 并定位条目目录（封面绝对路径随结果返回）。
    ArticleMeta(ItemId),
    /// 开发版测试样例：库挂载后后台补种（仅开发版构建编入）。
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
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
    /// Obsidian：从本机 `obsidian.json` 自动发现已登记且存在的库。
    ObsidianLoadVaults,
    /// 外部图库：扫描指定仓库根（只读；结果按仓库 id 归属）。
    QuietGalleryScan {
        repo_id: String,
        /// 扫描代际号：切仓库 / 重扫都会递增，迟到结果按代际丢弃。
        generation: u64,
        root: PathBuf,
        cache: PathBuf,
        /// 仓库类型：Quiet 走文档映射，Obsidian / 本机文件夹走通用图片目录扫描。
        kind: fullfold_core::config::settings::ExternalRepoKind,
        /// 取消标志：置 true 后扫描尽快返回 `CoreError::Canceled`。
        cancel: Arc<std::sync::atomic::AtomicBool>,
    },
    /// 启动后低优先级静默快刷外部仓库图片数：只回报数量，不切换/打断当前视图。
    ExternalRepoCountScan {
        repo_id: String,
        apple_stamp: Option<(u64, u64)>,
        root: PathBuf,
        cache: PathBuf,
        kind: fullfold_core::config::settings::ExternalRepoKind,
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
        /// 当前图库缓存根（Apple 照片 / 视频封面的落盘目录）。
        cache_root: PathBuf,
        /// 缩略图缓存代际号：换库 / 清空后旧结果直接丢弃。
        generation: u64,
        /// 取消标志：切仓库 / 换窗口时通知独立 Apple 工作线程尽快取消。
        cancel: Arc<AtomicBool>,
    },
    /// Quiet CLI：列出指定库下所有多级子文件夹。
    QuietLoadFolders {
        bin: PathBuf,
        library: String,
        /// 库唯一标识（优先库根路径，同名库互不串台）。
        library_key: String,
        /// 存在同名库时传精确库根给 `--library`，避免 ambiguous。
        cli_library: Option<PathBuf>,
    },
    /// Quiet CLI：在指定父目录下新建子文件夹。
    QuietCreateFolder {
        bin: PathBuf,
        library: String,
        library_key: String,
        cli_library: Option<PathBuf>,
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
    /// Obsidian 导出：优先官方 CLI，失败/缺失自动回退安全直写。
    ObsidianExport {
        ids: Vec<ItemId>,
        vault_root: PathBuf,
        note_folder: String,
        include_highlights: bool,
        open_after: bool,
        /// 单篇导出时弹窗里编辑过的标题（已清洗为安全文件名）。
        title_override: Option<String>,
    },
    /// Obsidian 导出：列出库内可存放的子文件夹（只读）。
    ObsidianLoadFolders {
        vault_root: PathBuf,
    },
    /// Obsidian 导出：在库内新建子文件夹。
    ObsidianCreateFolder {
        vault_root: PathBuf,
        parent: String,
        name: String,
    },
    /// 启动扫描：逐个检查已关联文档，变化则存版本，并重试待推批注。
    QuietSyncScan {
        sync_gen: u64,
    },
    /// 单篇轻量检查（窗口重新获得焦点时）：只核对当前文章，不做全库扫描。
    /// `manual` 为 true 表示用户手动点「立即同步」：即使已是最新也刷新同步时间并回执。
    QuietSyncDoc {
        id: ItemId,
        manual: bool,
        sync_gen: u64,
    },
    /// 应用 Quiet 侧的新改动：把最新正文写回 `files/content.md`（旧正文先备份）。
    QuietApplyRemote {
        id: ItemId,
    },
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
        /// 唤起失败时兜底在文件管理器中定位的本地文档路径（无则只报错）。
        fallback_path: Option<PathBuf>,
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
    /// 用某个版本快照恢复 Quiet 正文。
    QuietVersionRestore {
        id: ItemId,
        file: String,
    },
    /// 按关键词搜索 Quiet 已有文档（失联后重新指定用）。
    QuietSearchDocs {
        bin: PathBuf,
        library: Option<PathBuf>,
        query: String,
    },
    /// 把条目重新关联到一篇已有 Quiet 文档。
    QuietLinkDoc {
        id: ItemId,
        doc: QuietDoc,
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
    #[cfg(not(target_family = "wasm"))]
    VideoBridgeIntake {
        request: fullfold_bridge::VideoCaptureRequest,
        job_id: String,
    },
    /// 手动下载单条视频剪藏并原地升级为可播放；`cancel` 由界面持有用于取消。
    /// `video_id` 为 `Some` 时按多视频 ID 调用 `download_video_at`；`None` 默认下载首条视频。
    VideoDownload {
        id: ItemId,
        video_id: Option<String>,
        /// 界面侧 `downloads` 映射键里的 video_id（空串表示列表卡触发的默认首条）。
        key_video_id: String,
        cancel: Arc<AtomicBool>,
        /// 旧客户端兼容的一次性 Cookie header。
        cookie: Option<String>,
        /// 结构化 Cookie（桥侧新会话首选）。
        cookies: Vec<fullfold_core::video::StructuredCookie>,
        /// 已下载时也重新抓取（「重新下载视频」）。
        force: bool,
    },
    /// 检测视频引擎（yt-dlp / ffmpeg）安装状态；进入设置页时触发一次。
    VideoEnginesStatus,
    /// 安装一个视频引擎（显式同意体积后触发，后台线程执行）。
    VideoEnginesInstall {
        tool: fullfold_core::video::EngineTool,
        /// 取消标志：置 true 后下载尽快中止，界面显示「取消中」。
        cancel: Arc<AtomicBool>,
    },
    /// 从本地文件导入一个视频引擎（断网 / 无梯子兜底）。
    VideoEngineImport {
        tool: fullfold_core::video::EngineTool,
        path: PathBuf,
    },
    /// 网络代理连通性测试（设置页「测试连接」按钮）。
    ProxyTest {
        config: fullfold_core::net::ProxyConfig,
    },
    /// 扩展「在 Fullfold 中打开」：按条目 ID 定位并选中。
    OpenItemFromBridge {
        id: ItemId,
    },
    /// 删除已下载的本地视频文件但保留封面与文章正文（省空间）。
    DeleteVideoFile {
        id: ItemId,
        video_id: Option<String>,
    },
    /// 退出前有界等待在飞下载线程终止并同步清理残余临时文件；完成后回包放行关窗。
    CleanupVideoPartials(Vec<ItemId>),
    /// 本地桥收到自动配对请求：转发给界面顶部确认条。
    #[cfg(not(target_family = "wasm"))]
    BridgePairRequest {
        request: fullfold_bridge::PairRequestInfo,
    },
    /// 正文副表后台回填：独立线程分批补旧条目，慢速让出，可中断可续跑。
    BodyBackfill,
    /// 请求 Apple / iCloud 照片只读授权（系统弹窗）。
    ApplePhotosRequestPermission,
    /// 回到前台时核对授权及已有的部分授权集合，不枚举照片元数据。
    ApplePhotosCheck {
        repo_id: String,
        generation: u64,
        epoch: u64,
        previous: fullfold_core::apple_photos::PhotoPermission,
        limited_ids: Option<Vec<String>>,
    },
    /// Apple 照片高清预览：按需联网拉取并写入本地缓存文件。
    ApplePhotosPreview {
        local_id: String,
        width: u32,
        height: u32,
        dest: PathBuf,
        /// 预览请求代际：切图 / 关闭预览后旧结果丢弃。
        generation: u64,
        cancel: Arc<AtomicBool>,
    },
    /// Apple 照片视频：按需联网导出原件到本地缓存文件后播放。
    ApplePhotosVideoPrepare {
        local_id: String,
        filename: String,
        dest: PathBuf,
        generation: u64,
        cancel: Arc<AtomicBool>,
    },
    /// Apple 照片一键导入本地图库（照片转高清 JPEG，视频复制原件并生成封面）。
    ApplePhotosImport {
        items: Vec<AppleImportItem>,
        folder: Option<FolderId>,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    },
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
    /// 是否已安装且校验标记一致（应用管理或本地导入都算）。
    pub installed: bool,
    /// 安装来源；未安装为 `None`。
    pub kind: Option<fullfold_core::video::InstalledKind>,
    /// 已安装的可执行文件路径。
    pub path: Option<PathBuf>,
    /// 本机 PATH 里找到的同名引擎（可直接复用，未安装时兜底）。
    pub system_path: Option<PathBuf>,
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
        /// 补丁落库前的高亮列表：用于识别批注的新增 / 修改 / 删除。
        prev_highlights: Vec<Highlight>,
        result: std::result::Result<Item, String>,
    },
    OpDone {
        what: &'static str,
        result: std::result::Result<(), String>,
    },
    ImportProgress(ImportProgress),
    ImportDone(std::result::Result<ImportReport, String>),
    CacheUsage(std::result::Result<CacheUsage, String>),
    CacheCleared(std::result::Result<u64, String>),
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
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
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
    /// Obsidian 自动发现的库列表（只含当前存在的目录）。
    ObsidianVaults(Vec<fullfold_core::external_source::ObsidianVault>),
    /// Quiet 图库扫描结果：携带仓库 id，界面侧据此丢弃切走后返回的旧结果。
    QuietGalleryScanned {
        repo_id: String,
        generation: u64,
        result: std::result::Result<QuietGalleryOutcome, String>,
    },
    /// Quiet 图库扫描进度（后台节流后上报）。
    QuietGalleryProgress {
        repo_id: String,
        generation: u64,
        progress: fullfold_core::quiet_gallery::ScanProgress,
    },
    /// Quiet 图库扫描被取消（不落错误态，保留已有结果）。
    QuietGalleryCanceled {
        repo_id: String,
        generation: u64,
    },
    /// 外部仓库计数快刷结果：只更新侧栏计数与持久化缓存；`None` 表示跳过（如未授权 Apple 照片）。
    ExternalRepoCountScanned {
        repo_id: String,
        apple_stamp: Option<(u64, u64)>,
        result: std::result::Result<Option<usize>, String>,
    },
    /// Quiet 图库缩略图生成结果。
    QuietThumb {
        source: PathBuf,
        px: u32,
        generation: u64,
        path: std::result::Result<PathBuf, String>,
    },
    /// Apple 照片授权状态更新。
    ApplePhotosStatus(fullfold_core::apple_photos::PhotoPermission),
    ApplePhotosChecked {
        repo_id: String,
        generation: u64,
        epoch: u64,
        result: Option<(fullfold_core::apple_photos::PhotoPermission, bool)>,
    },
    /// None 表示未获读取权限，或权限变化使之前的数据失效。
    ApplePhotosRead {
        repo_id: String,
        generation: u64,
        permission: fullfold_core::apple_photos::PhotoPermission,
        result: Option<std::result::Result<QuietGalleryOutcome, String>>,
    },
    /// Apple 照片高清预览结果。
    ApplePhotosPreview {
        local_id: String,
        generation: u64,
        result: AppleFetchOutcome,
    },
    /// Apple 照片视频按需准备结果。
    ApplePhotosVideoPrepared {
        local_id: String,
        generation: u64,
        result: AppleFetchOutcome,
    },
    QuietFolders {
        library_key: String,
        result: std::result::Result<Vec<QuietFolder>, String>,
    },
    QuietFolderCreated {
        library: String,
        library_key: String,
        cli_library: Option<PathBuf>,
        result: std::result::Result<String, String>,
    },
    QuietCliDone(std::result::Result<String, String>),
    /// Obsidian 导出进度：已处理 / 总数 / 当前标题。
    ObsidianExportProgress {
        done: usize,
        total: usize,
        title: String,
    },
    /// Obsidian 导出完成：成功提示或错误文本。
    ObsidianExportDone(std::result::Result<String, String>),
    /// Obsidian 库内子文件夹列表。
    ObsidianFolders {
        vault_root: PathBuf,
        result: std::result::Result<Vec<String>, String>,
    },
    /// Obsidian 库内新建子文件夹结果（返回库内相对路径）。
    ObsidianFolderCreated {
        vault_root: PathBuf,
        result: std::result::Result<String, String>,
    },
    /// 启动扫描的单项结果：失联标记、新版本、推送计数、错误与刷新后的条目。
    QuietSyncItem {
        sync_gen: u64,
        manual: bool,
        id: ItemId,
        lost: bool,
        version: Option<QuietVersion>,
        pushed: usize,
        pending: usize,
        /// Quiet 侧是否有尚未应用到正文的新改动（含此前已提示过的）。
        remote_pending: bool,
        /// 本项同步中遇到的真实错误（读信息 / 读正文 / 批注 / 保存）。
        error: Option<String>,
        item: Option<Item>,
    },
    /// 启动扫描结束；`error` 为整体不可用原因（如未安装 CLI）。
    QuietScanDone {
        sync_gen: u64,
        manual: bool,
        error: Option<String>,
    },
    /// 「更新到本文」结果。
    QuietRemoteApplied {
        id: ItemId,
        result: std::result::Result<QuietApplyOutcome, String>,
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
    /// 版本恢复结果（Quiet 与 Fullfold 本地正文均已同步写回）。
    QuietVersionRestored {
        id: ItemId,
        result: std::result::Result<QuietApplyOutcome, String>,
    },
    /// Quiet 文档搜索结果。
    QuietDocsFound {
        result: std::result::Result<Vec<crate::quiet_cli::QuietDocHit>, String>,
    },
    /// 重新关联到已有文档的结果。
    QuietDocLinked {
        id: ItemId,
        result: std::result::Result<Item, String>,
    },
    /// 批量导出进度：当前处理到第几篇。
    QuietImportProgress {
        done: usize,
        total: usize,
        title: String,
    },
    /// 本地桥捕获落库完成（新增/重复数，成功后刷新列表）。
    CaptureSaved {
        accepted: usize,
        duplicates: usize,
        kind: CaptureKind,
    },
    /// 粘贴链接秒存完成。
    VideoIntakeDone {
        result: std::result::Result<VideoIntakeNotice, String>,
    },
    /// 视频秒存失败（含桥「存视频」）：桌面端给持久通知，绝不只写日志。
    VideoIntakeFailed {
        title: String,
        reason: String,
    },
    /// 视频引擎未安装：给带「一键去安装」的持久通知。
    VideoEngineRequired {
        message: String,
    },
    /// 视频下载进度；`phase` 为 `resolve` / `download` / `finalize` / `retry`。
    VideoDownloadProgress {
        id: ItemId,
        video_id: String,
        phase: &'static str,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: Option<u64>,
    },
    /// 视频下载结束（成功或失败）。
    VideoDownloadDone {
        id: ItemId,
        video_id: String,
        result: std::result::Result<fullfold_core::video::VideoDownloadSummary, String>,
    },
    /// 删除本地视频仅留封面完成（返回释放字节数）。
    VideoFileDeleted {
        id: ItemId,
        video_id: Option<String>,
        result: std::result::Result<u64, String>,
    },
    /// 「中断并退出」后台等待 + 清理完成，界面据此放行关窗。
    VideoCloseCleanupDone {
        all_stopped: bool,
        cleaned: usize,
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
    /// 视频引擎本地导入结束。
    VideoEngineImported {
        tool: fullfold_core::video::EngineTool,
        result: std::result::Result<PathBuf, String>,
    },
    /// 网络代理连通性测试结果（中文人话）。
    ProxyTestResult {
        result: std::result::Result<String, String>,
    },
    /// 扩展请求「在 Fullfold 中打开」某条目。
    BridgeOpenItem {
        id: ItemId,
    },
    /// 方案 A：本地桥收到自动配对请求，交给顶部温和确认条。
    BridgePairRequest {
        request: fullfold_bridge::PairRequestInfo,
    },
    Notice(String),
    Rescanned(std::result::Result<(), String>),
    /// 正文副表回填结束：`indexed` 为本次回填条数，`ms` 为总耗时。
    BodyBackfillDone {
        indexed: usize,
        ms: u64,
    },
}
