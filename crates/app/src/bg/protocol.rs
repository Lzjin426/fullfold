//! Background job and message protocol.
use super::*;
pub use super::protocol_msgs::{AppleFetchOutcome, ApplePreviewOrigin};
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
    /// Eagle 内存目录中的可见文件夹树与素材归属（受保护子树已剔除）；skipped_links 为被跳过的链接数。
    pub eagle_folders: Option<EagleFolderNav>, pub skipped_links: usize,
}
/// Eagle 可见文件夹节点（来自内存目录，受密码保护子树绝不进入此结构）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EagleFolderNode {
    pub id: String,
    pub name: String,
    pub path: String,
    pub children: Vec<EagleFolderNode>,
}
/// 当前选中的 Eagle 文件夹范围信息（用于筛选栏展示与复验）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EagleFolderScope {
    pub id: String,
    pub name: String,
    pub path: String,
}

/// Eagle 图库可见文件夹树与「素材相对路径 → 可见文件夹 ID」归属。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EagleFolderNav {
    pub tree: Vec<EagleFolderNode>,
    pub by_rel: std::collections::HashMap<String, Vec<String>>,
}

impl EagleFolderNav {
    fn collect_ids(node: &EagleFolderNode, out: &mut std::collections::HashSet<String>) {
        out.insert(node.id.clone());
        for child in &node.children {
            Self::collect_ids(child, out);
        }
    }

    fn find<'a>(nodes: &'a [EagleFolderNode], id: &str) -> Option<&'a EagleFolderNode> {
        for node in nodes {
            if node.id == id {
                return Some(node);
            }
            if let Some(found) = Self::find(&node.children, id) {
                return Some(found);
            }
        }
        None
    }

    fn flatten_into(
        nodes: &[EagleFolderNode],
        depth: usize,
        out: &mut Vec<(usize, EagleFolderScope)>,
    ) {
        for node in nodes {
            out.push((
                depth,
                EagleFolderScope {
                    id: node.id.clone(),
                    name: node.name.clone(),
                    path: node.path.clone(),
                },
            ));
            Self::flatten_into(&node.children, depth + 1, out);
        }
    }
    /// 按可见树先序展开（父在前、子缩进一层）。
    pub(crate) fn flatten(&self) -> Vec<(usize, EagleFolderScope)> {
        let mut out = Vec::new(); Self::flatten_into(&self.tree, 0, &mut out);
        out
    }

    /// 只查找当前可见树中的文件夹；受保护/未知 ID 返回 None。
    pub(crate) fn find_scope(&self, id: &str) -> Option<EagleFolderScope> {
        Self::find(&self.tree, id).map(|node| EagleFolderScope {
            id: node.id.clone(),
            name: node.name.clone(),
            path: node.path.clone(),
        })
    }

    /// 当前可见树中的全部文件夹 ID。
    pub(crate) fn visible_ids(&self) -> std::collections::HashSet<String> {
        let mut out = std::collections::HashSet::new();
        for node in &self.tree {
            Self::collect_ids(node, &mut out);
        }
        out
    }

    /// 按可见文件夹 ID 过滤图片：同图多文件夹时在每个所属文件夹视图各出现一次，
    /// 结果按 rel 去重；未知/受保护文件夹 ID 返回 None（绝不退化成全部）。
    pub(crate) fn images_in_folder(
        &self,
        base: &[fullfold_core::quiet_gallery::QuietImage],
        folder_id: &str,
    ) -> Option<Vec<fullfold_core::quiet_gallery::QuietImage>> {
        let scope = self.find_scope(folder_id)?;
        let visible = self.visible_ids();
        if !visible.contains(&scope.id) {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let images: Vec<_> = base
            .iter()
            .filter(|image| {
                if !seen.insert(image.rel.clone()) {
                    return false;
                }
                self.by_rel
                    .get(&image.rel)
                    .is_some_and(|ids| ids.iter().any(|id| visible.contains(id) && id == &scope.id))
            })
            .cloned()
            .collect();
        Some(images)
    }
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

/// 重试清理外部关联的结果结论：Cleaned 真清理；Stale 旧删除/已重建/切库等被拒且未写盘。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagCleanupOutcome { Cleaned, Stale }
pub enum Job {
    Open { path: PathBuf },
    SetFake,
    Query {
        generation: u64,
        filter: Filter,
        sort: Sort,
    },
    Counts(Option<ScopeFilter>),
    Tags(Option<ScopeFilter>),
    Folders(Option<ScopeFilter>),
    GalleryDestinations { stamp: String, request_id: u64 },
    QuickJumpDestinations { library_stamp: String, request_id: u64 },
    Item { id: ItemId, want_exif: bool },
    SearchPreviewDetail { id: ItemId, library_gen: u64, request_id: u64 },
    Items(Vec<ItemId>),
    Patch { id: ItemId, patch: Patch },
    /// 媒体标注专用串行操作：绑定资料库代次、媒体目标与请求号，后台读取最新权威条目执行。
    PatchMediaNotes {
        id: ItemId,
        library_gen: u64,
        target: crate::state::media_notes::MediaNoteTarget,
        request_id: u64,
        op: crate::state::media_notes_queue::MediaNotesJobOp,
    },
    PatchMany {
        ids: Vec<ItemId>,
        patch: Patch,
    },
    /// 逐项写入评分并回报每项结果（失败项由核心回读真实值）。
    RateSelection {
        library_gen: u64,
        request_id: u64,
        ids: Vec<ItemId>,
        rating: u8,
    },
    /// 只读刷新指定条目的当前真实评分（用户确认未确认评分）。
    RefreshRatings { library_gen: u64, request_id: u64, ids: Vec<ItemId> },
    Trash(Vec<ItemId>),
    /// 前台发起的移入回收站：按请求号回传逐项结果，驱动成功提示与撤销栈。
    TrashTracked { ids: Vec<ItemId>, request_id: u64 },
    /// 前台撤销/恢复发起的恢复：按请求号回传逐项结果，驱动成功提示与撤销栈。
    RestoreTracked { ids: Vec<ItemId>, request_id: u64 },
    Purge(Vec<ItemId>),
    EmptyTrash { stamp: String, request_id: u64, expected: Option<std::sync::Arc<TrashSnapshot>> },
    RestoreAll { stamp: String, request_id: u64 },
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
    RenameFolder { id: FolderId, name: String },
    SetFolderColor { id: FolderId, color: Option<String> },
    /// 设置文件夹图标与颜色（图标仅内置线性图标或单个 Emoji；`None` 恢复默认）。
    SetFolderStyle { id: FolderId, icon: Option<IconSpec>, color: Option<String> },
    /// 设置标签图标与颜色（`None` 恢复默认 `#` 与中性灰）。
    SetTagStyle { name: String, scope: ScopeFilter, icon: Option<IconSpec>, color: Option<String> },
    DeleteFolder(FolderId),
    /// 仅在同库、文件夹仍存在、条数为 0 且无任何子目录时删除（用于安全撤回新建文件夹）。
    DeleteEmptyFolder { id: FolderId, library_root: PathBuf },
    /// 带批次号与库路径的逐条标签修改：后台回读现行标签后写入最小差集并分别回报成功/失败。
    PatchTagBatch { batch_id: u64, library_root: PathBuf, entries: Vec<(ItemId, Vec<String>, Vec<String>)> },
    MoveFolder {
        id: FolderId,
        new_parent: Option<FolderId>,
    },
    ImportInto {
        sources: Vec<ImportSource>,
        folder: Option<FolderId>,
        /// 批量导入取消旗标：每个文件之间检查，取消后已导入的保留。
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// 外部只读仓库导入：后台按当前库外部标签记录核对后随原件带入标签。
        external_tags: Option<ExternalImportTags>,
        /// Eagle 只读来源条目：后台在最终读取前复用核心校验复核可见性与当前合法普通原图。
        eagle_checks: Vec<EagleOriginalCheck>,
    },
    /// 真实磁盘占用只读统计与安全清理（设置 → 磁盘空间）。
    StorageUsage,
    StorageSafeClean { request_id: u64 },
    ReleaseOfflineVideos { request_id: u64, targets: Vec<VideoReleaseTarget> },
    /// 生成图库缩略图；`generation` 标识请求代际，换库后旧回包由界面丢弃。
    Thumb { id: ItemId, px: u32, generation: u64 },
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
    #[doc = "三栏剪藏阅读器一次性加载完整条目、目录、正文与本地快照路径。"] ArticleFull(ItemId), #[doc(hidden)] ArticleFullRequest { id: ItemId, generation: u64 },
    ArticleSnapshot(ItemId), #[doc(hidden)] ArticleSnapshotRequest { id: ItemId, generation: u64 },
    /// 查询当前文章候选配图的图库入库状态（只读，不写盘）。
    ArticleImageStatuses {
        library_gen: u64,
        article_id: ItemId,
        round: u64,
        dests: Vec<String>,
    },
    /// 把正文配图硬链接加入图库（不静默复制；链接不支持时回报明确原因）。
    AdoptArticleImage {
        library_gen: u64,
        request_id: u64,
        article_id: ItemId,
        dest: String,
    },
    /// 用户明确选择「保存副本」后的独立复制（重新校验来源与去重）。
    SaveArticleImageCopy {
        library_gen: u64,
        request_id: u64,
        article_id: ItemId,
        dest: String,
    },
    /// 恢复回收站中已有的同图条目（仅用户确认后执行）。
    RestoreAdoptedImage {
        library_gen: u64,
        request_id: u64,
        article_id: ItemId,
        dest: String,
        item_id: ItemId,
    },
    /// 按偏移分页读取派生剪藏配图目录（只读派生索引，不写主图库）。
    ClipImagesPage {
        library_gen: u64, request_id: u64, offset: usize, limit: usize,
        reset_unreadable_cursor: bool,
    },
    /// 有界后台增量加载一步：补齐尚未进入派生索引的文章配图槽位。
    ClipImagesBackfill {
        library_gen: u64,
        request_id: u64,
        limit: usize,
    },
    /// 有界主动重试读取失败的剪藏文章配图槽位（不重读正常文章）。
    ClipImagesRetryUnreadable {
        library_gen: u64,
        request_id: u64,
        limit: usize,
    },
    /// 剪藏正文配图的派生缩略图（不写入主图库，不污染条目）。
    ClipImageThumb {
        source: PathBuf,
        px: u32,
        generation: u64,
        request_id: u64,
    },
    /// 解析某张图库图片的全部出处（跨库与失效引用由核心过滤）。
    ItemSources {
        library_gen: u64,
        item_id: ItemId,
        source_seq: u64,
    },
    /// 批量把剪藏正文配图加入图库（逐项复用单张采纳与去重）。
    AdoptClipImages {
        library_gen: u64,
        batch_id: u64,
        targets: Vec<(ItemId, String)>,
    },
    OpenUrl(String),
    OpenItemSource(ItemId), // 条目来源页：优先本机私有打开链接，缺失时回退已清洗来源
    /// 用系统默认应用/浏览器打开指定本地文件（如离线 snapshot.html）。
    OpenPath(PathBuf),
    /// Quiet 导出（无 CLI 时的兜底）：生成 DocxXML，写入 `dest`，资源复制到同目录 `.assets/`。
    QuietExport {
        id: ItemId,
        dest: PathBuf,
        target_lang: Option<String>,
    },
    /// Quiet CLI：探测 CLI 并列出所有 Quiet 库。
    QuietLoadLibraries,
    /// Obsidian / Logseq 文件版 / 思源：本机登记只读发现。
    ObsidianLoadVaults, ExternalPresetDiscover(fullfold_core::external_presets::FolderPreset),
    /// 外部图库：扫描指定仓库根（只读；结果按仓库 id 归属）。
    QuietGalleryScan {
        repo_id: String,
        /// 扫描代际号：切仓库 / 重扫都会递增，迟到结果按代际丢弃。
        generation: u64,
        root: PathBuf,
        cache: PathBuf,
        /// 仓库类型：Quiet 走文档映射，Obsidian / 本机文件夹走通用图片目录扫描。
        kind: fullfold_core::config::settings::ExternalRepoKind,
        /// Eagle 是否强制重读内存目录（用户显式刷新）；其他仓库忽略。
        force_reload: bool,
        /// 取消标志：置 true 后扫描尽快返回 `CoreError::Canceled`。
        cancel: Arc<std::sync::atomic::AtomicBool>,
    },
    /// 卸载 Eagle 仓库时丢弃后台内存目录缓存（不触碰 Eagle 库文件）。
    EagleCatalogDrop { repo_id: String },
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
        /// 缩略图缓存代际号：换库后旧结果直接丢弃。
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
        target_lang: Option<String>,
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
        /// 为 `true` 时作为普通自选文件夹导出（Markdown + `assets/`），跳过 Obsidian CLI 与 `.obsidian/`。
        plain_folder: bool,
        target_lang: Option<String>,
    },
    PdfExport { ids: Vec<ItemId>, include_highlights: bool, title_override: Option<String>, font_family: Option<String>, font_preset: String },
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
        library_stamp: String,
        payload: CapturePayload,
        reply: std::sync::mpsc::SyncSender<std::result::Result<CaptureReport, String>>,
    },
    /// 用户在重抓询问弹窗确认后执行覆盖或新建落盘；各字段与确认弹窗绑定同一库/版本/请求。
    ApplyRecapture {
        library_stamp: String,
        request_id: u64,
        item_version: String,
        item_id: ItemId,
        payload: CapturePayload,
        choice: fullfold_core::recapture::RecaptureChoice,
    },
    /// 桌面粘贴链接：探测元数据后秒存进剪藏栏。
    VideoProbeAndSave {
        url: String,
    },
    /// 本地桥「存视频」：只做秒存（封面 + 元数据）；`job_id` 仅用于日志关联。
    #[cfg(not(target_family = "wasm"))]
    VideoBridgeIntake {
        request: fullfold_bridge::VideoCaptureRequest,
        job_id: String,
        library_stamp: String,
        /// 登记落盘完成（成功/失败）后回给桥请求线程：只有收到成功才允许回 HTTP 202。
        reply: std::sync::mpsc::SyncSender<std::result::Result<(), String>>,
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
    ProxyTest { request_id: u64, config: fullfold_core::net::ProxyConfig },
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
    /// 主色元数据后台回填：独立线程分批重算旧版本条目的色板并刷新索引，不阻塞前台。
    PaletteBackfill,
    /// 请求 iCloud 照片只读授权（系统弹窗）。
    ApplePhotosRequestPermission,
    /// 回到前台时核对授权及已有的部分授权集合，不枚举照片元数据。
    ApplePhotosCheck {
        repo_id: String,
        generation: u64,
        epoch: u64,
        previous: fullfold_core::apple_photos::PhotoPermission,
        limited_ids: Option<Vec<String>>,
    },
    /// 按需读取当前授权范围内的用户相簿与「最近添加」（仅含可见资产 ID，不触发云端下载）。
    ApplePhotosAlbums {
        repo_id: String,
        generation: u64,
        epoch: u64,
        limited_ids: Option<Vec<String>>,
        cancel: Arc<AtomicBool>,
    },
    /// 批量查询当前打开资料库中带 `apple-photo://` 来源标识的未删除条目 ID。
    ApplePhotosImportedIds {
        library_root: PathBuf,
        generation: u64,
    },
    /// Apple 当前屏自动补图：只回传目标尺寸字节，由 UI 复核后落盘；不下载预览或原件。
    ApplePhotosAutoThumb {
        local_id: String,
        px: u32,
        /// 自动请求代次：滚走 / 取消 / 换库后旧回包丢弃。
        generation: u64,
        cancel: Arc<AtomicBool>,
    },
    /// Apple 照片高清预览：按需联网拉取并写入本地缓存文件。
    ApplePhotosPreview {
        local_id: String,
        width: u32,
        height: u32,
        dest: PathBuf,
        /// 预览请求代际：切图 / 关闭预览后旧结果丢弃。
        generation: u64,
        cancel: Arc<AtomicBool>, origin: ApplePreviewOrigin,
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
    /// 外部 Folder 图片标签核对：后台串行打开库内 store，只核对目标图片内容摘要。
    ExternalFolderTagsResolve {
        library_root: PathBuf,
        repo_id: String,
        source_id: String,
        root: PathBuf,
        rel: String,
        generation: u64,
    },
    /// 外部 Folder 跨目录标签筛选：只查已打标记录与允许来源交集，按需核对实际候选。
    ExternalFolderTagFilter {
        library_root: PathBuf,
        round: u64,
        tags: Vec<String>,
        sources: Vec<ExternalFolderFilterSource>,
    },
    /// 主库删除标签已成功后，单独重试清理外部文件夹旧关联（不再触碰主库标签）。
    ExternalFolderTagCleanup {
        library_root: PathBuf,
        name: String,
        delete_id: u64,
    },
    /// 外部图片搜索（本机文件夹 / Quiet / Obsidian）：先回报已有索引结果，
    /// 再按需在后台同步未索引来源后回报更新结果（不阻塞界面线程）。
    ExternalSearch {
        library_root: PathBuf,
        generation: u64,
        round: u64,
        query: fullfold_core::external_search::ExternalSearchQuery,
        repos: Vec<ExternalSearchRepo>,
        /// 本会话尚未同步过的仓库 id；空表示只查已有索引。
        sync_repos: Vec<String>,
    },
    /// Ctrl+K 图像搜索面板外部命中：只读已有索引，必要时按需后台同步来源后更新。
    PanelExternalSearch {
        library_root: PathBuf,
        generation: u64,
        query: fullfold_core::external_search::ExternalSearchQuery,
        repos: Vec<ExternalSearchRepo>,
        sync_repos: Vec<String>,
    },
    /// 读取活跃外部来源的已验证标签计数（只读已有索引，不扫盘、不读原件）。
    ExternalTagCounts {
        library_root: PathBuf,
        generation: u64,
        repos: Vec<ExternalSearchRepo>,
    },
    /// 外部搜索结果缩略图：按绝对路径生成/取缓存，云端占位不打开下载。
    ExternalThumb {
        id: ItemId,
        source: PathBuf,
        px: u32,
        generation: u64,
    },
    /// 外部 Folder 图片单图标签增删：校验库、来源、内容摘要与已有标签目录后串行写入。
    ExternalFolderTagEdit {
        batch_id: u64,
        library_root: PathBuf,
        repo_id: String,
        source_id: String,
        root: PathBuf,
        rel: String,
        tag: String,
        remove: bool,
        expected_sha256: Option<String>,
        scope: ScopeFilter,
        generation: u64,
    },
    TranslationLoad { request_id: u64, key: fullfold_core::translate::TranslationKey },
    TranslationRun { request_id: u64, request: super::translation_types::TranslationRunRequest },
    TranslationSelection { request_id: u64, clip_id: ItemId, text: String, context: String, settings: fullfold_core::translate::TranslationSettings, secrets: fullfold_core::translate::TranslationSecrets },
    TranslationTest { request_id: u64, settings: fullfold_core::translate::TranslationSettings, secrets: fullfold_core::translate::TranslationSecrets },
    TranslationTitles { request_id: u64, target_lang: String, engine_key: String },
    TranslationCacheInfo { request_id: u64 },
    TranslationCacheClear { request_id: u64 }, CloudSync(super::protocol_cloud::CloudJob),
    Rescan,
    /// 图库迁移 / 整库导出任务（详情见 `MigrationJob`）。
    Migration(MigrationJob),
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
    /// 拖拽松手请求的自动下载：只由 VideoIntakeDone 处理时立即触发一次。
    pub auto_download: bool,
}
pub use super::protocol_msgs::Msg;
/// 外部 Folder 图片标签核对结果（仅 `Verified` 允许展示标签）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalTagLookupOutcome {
    Untagged,
    Verified { tags: Vec<String>, sha256: String },
    Replaced { sha256: String },
    Hidden,
}
/// 外部 Folder 图片单图标签写入成功后返回的标签与当前内容摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalTagWriteResult {
    pub tags: Vec<String>,
    pub sha256: String,
}
/// 跨文件夹筛选允许访问的已挂载 Folder 来源。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalFolderFilterSource {
    pub repo_id: String,
    pub source_id: String,
    pub root: PathBuf,
}
/// 跨文件夹筛选命中项：携带所属仓库/来源根与实际图片元数据。
#[derive(Clone, Debug)]
pub struct ExternalFolderFilterHit {
    pub repo_id: String,
    pub source_id: String,
    pub root: PathBuf,
    pub image: fullfold_core::quiet_gallery::QuietImage,
}
/// 外部图片搜索来源（侧栏仓库 + 当前扫描根）。
#[derive(Clone, Debug)]
pub struct ExternalSearchRepo {
    pub repo_id: String,
    pub repo_name: String,
    pub kind: fullfold_core::config::settings::ExternalRepoKind,
    /// 实际扫描根（Obsidian 解析附件目录后可能不是仓库根）。
    pub scan_root: PathBuf,
    /// 仓库根（用于所属文件夹展示前缀）。
    pub repo_root: PathBuf,
}
/// 外部导入时待后台核对的标签来源条目：原文件路径 + 标签来源根 + 相对路径。
#[derive(Clone, Debug)]
pub struct ExternalImportTagEntry {
    pub path: PathBuf,
    pub root: PathBuf,
    pub rel: String,
}

/// 一条 Eagle 选中导入的原图校验上下文：界面路径 + 来源根 + 相对路径。
#[derive(Clone, Debug)]
pub struct EagleOriginalCheck {
    pub path: PathBuf,
    pub root: PathBuf,
    pub rel: String,
}

/// 外部导入随原件携带标签所需上下文。
#[derive(Clone, Debug)]
pub struct ExternalImportTags {
    pub library_root: PathBuf,
    pub entries: Vec<ExternalImportTagEntry>,
}
