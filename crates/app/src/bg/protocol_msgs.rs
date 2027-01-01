//! 后台消息枚举（从协议文件按职责拆出，保持 `bg::Msg` 导出不变）。

use super::*;

pub enum TrashReview {
    Review(TrashSnapshot),
    Deleted(DeleteOutcome),
}

/// Apple 高清预览请求 / 回包来源：主预览与独立对照窗各自维护状态机，互不 cancel。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApplePreviewOrigin {
    #[default]
    Preview,
    Compare,
}

/// Apple 照片按需预览 / 自动缩略图 / 原件导出的结果。
#[derive(Debug, Clone)]
pub enum AppleFetchOutcome {
    /// 成功写入本地缓存文件（预览/视频等由后台落盘的路径）。
    Ready(PathBuf),
    ReadyBytes(Vec<u8>), // 后台不落盘；UI 复核代次/权限/当前屏/手动优先后写缓存
    /// 原件只在 iCloud 云端，当前未联网或未下载。
    CloudOnly,
    /// 请求被系统/PhotoKit 取消：UI 清在途并可受控重试。
    Canceled,
    TimedOut(String), // 等待读取超时：可恢复，不冒充云端/永久失败
    Busy(String), // 暂时拥塞 / 后台队列满：可恢复，退避重试
    /// 其它失败原因。
    Failed(String),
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
    GalleryDestinations { stamp: String, request_id: u64, result: std::result::Result<Vec<Folder>, String> },
    QuickJumpDestinations {
        library_stamp: String,
        request_id: u64,
        result: std::result::Result<crate::state::quick_jump::JumpDestinations, String>,
    },
    /// 新建文件夹成功回包：携带真实 `Folder`（含 id）与所属库路径，供安全撤回使用。
    FolderCreated {
        library_root: PathBuf,
        result: std::result::Result<Folder, String>,
    },
    /// 撤回新建文件夹完成回包：携带目标 id 与所属库路径，防重叠/迟到误判。
    FolderUndoDone {
        id: FolderId,
        library_root: PathBuf,
        result: std::result::Result<(), String>,
    },
    /// 标签批次提交完成回包：仅携带实际改动差集的成功项与失败项。
    TagBatchDone {
        batch_id: u64,
        library_root: PathBuf,
        succeeded: Vec<(ItemId, Vec<String>, Vec<String>)>,
        failed: Vec<(ItemId, Vec<String>, Vec<String>, String)>,
    },
    Item {
        id: ItemId,
        item: std::result::Result<Item, String>,
        exif: Option<std::result::Result<Exif, String>>,
    },
    /// 搜索预览详情回包：按库代次与请求号匹配界面挂起请求，避免跨库/迟到串数据。
    SearchPreviewDetail {
        id: ItemId,
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<Item, String>,
    },
    Items(Vec<Item>),
    Patched {
        id: ItemId,
        /// 补丁落库前的高亮列表：用于识别批注的新增 / 修改 / 删除。
        prev_highlights: Vec<Highlight>,
        result: std::result::Result<Item, String>,
    },
    /// 删除操作前的权威快照（先于 MediaNotesPatched 到达同一通道，用于生成准确撤销项）。
    MediaNotesDeleteCaptured {
        id: ItemId,
        library_gen: u64,
        target: crate::state::media_notes::MediaNoteTarget,
        request_id: u64,
        snapshot: Option<crate::state::media_notes_queue::DeletedNoteSnapshot>,
    },
    /// 媒体标注操作回包：资料库代次/目标/请求号与界面挂起项严格匹配后才生效。
    MediaNotesPatched {
        id: ItemId,
        library_gen: u64,
        target: crate::state::media_notes::MediaNoteTarget,
        request_id: u64,
        result: std::result::Result<Item, String>,
    },
    /// 评分逐项写入结果（含失败回读的真实条目）。
    RatingSaved {
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<Vec<RatingPatchOutcome>, String>,
    },
    /// 评分刷新结果：逐项真实条目（读取失败为 None）；只读不写库。
    RatingsRefreshed {
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<Vec<(ItemId, Option<Item>)>, String>,
    },
    OpDone {
        what: &'static str,
        result: std::result::Result<(), String>,
    },
    /// 移入回收站/恢复的逐项结果：绑定库身份与请求号，迟到回包不得驱动当前界面提示与撤销栈。
    TrashRestoreDone {
        what: &'static str,
        library_stamp: String,
        request_id: u64,
        succeeded: Vec<ItemId>,
        failed: usize,
        error: Option<String>,
    },
    TrashReview {
        stamp: String,
        request_id: u64,
        result: std::result::Result<TrashReview, String>,
    },
    /// 清空回收站/彻底删除完成回包：携带实际已删 ID、失败数与首错（部分失败也回报已完成项）。
    TrashOpDone {
        empty_trash: bool,
        library_root: PathBuf,
        deleted: Vec<ItemId>,
        failed: usize,
        error: Option<String>,
    },
    /// 全局删标部分成功：主库标签已删除，但外部文件夹关联清理失败（需保留失败提示与重试）。
    TagDeletePartial {
        library_root: PathBuf,
        name: String,
        delete_id: u64,
        error: String,
    },
    /// 重试清理外部文件夹旧关联的结果（只清理外部元数据，不改主库标签）。
    ExternalFolderTagCleanupDone {
        library_root: PathBuf,
        name: String,
        delete_id: u64,
        result: std::result::Result<TagCleanupOutcome, String>,
    },
    ImportProgress(ImportProgress),
    ImportDone(std::result::Result<ImportReport, String>),
    StorageUsage {
        stamp: String,
        result: std::result::Result<DiskSpaceReport, String>,
    },
    StorageSafeCleanDone {
        stamp: String,
        request_id: u64,
        result: std::result::Result<SafeCleanOutcome, String>,
    },
    /// 离线视频释放完成：按请求号匹配，携带实际释放目标与失败原因。
    VideoReleaseDone {
        stamp: String,
        request_id: u64,
        result: std::result::Result<VideoReleaseOutcome, String>,
    },
    Thumb {
        id: ItemId,
        px: u32,
        generation: u64,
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
        snapshot_available: bool,
        /// 旧剪藏公开内容无法安全解析时的隔离原因；安全时为 `None`。
        quarantine: Option<fullfold_core::QuarantineReason>,
        /// 视频条目附带可播放状态；非视频为 `None`。
        video: Option<ReaderVideoState>,
    },
    ArticleSnapshot {
        id: ItemId,
        result: std::result::Result<fullfold_core::ArticleSnapshot, String>,
    },
    ArticleImageStatuses {
        library_gen: u64,
        article_id: ItemId,
        round: u64,
        result: std::result::Result<Vec<ArticleImageStatus>, String>,
    },
    ArticleImageAdopted {
        library_gen: u64,
        request_id: u64,
        article_id: ItemId,
        dest: String,
        copy: bool,
        result: std::result::Result<AdoptImageOutcome, String>,
    },
    ArticleImageRestored {
        library_gen: u64,
        request_id: u64,
        article_id: ItemId,
        dest: String,
        item_id: ItemId,
        result: std::result::Result<(), String>,
    },
    ClipImagesPage {
        library_gen: u64,
        request_id: u64,
        offset: usize,
        result: std::result::Result<ClipImagePage, String>,
    },
    ClipImagesBackfill {
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<ClipImageBackfill, String>,
    },
    ClipImagesRetryUnreadable {
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<ClipImageBackfill, String>,
    },
    ClipImageThumb {
        source: PathBuf,
        px: u32,
        generation: u64,
        request_id: u64,
        result: std::result::Result<PathBuf, String>,
    },
    ItemSources {
        library_gen: u64,
        item_id: ItemId,
        source_seq: u64,
        result: std::result::Result<Vec<ResolvedItemSource>, String>,
    },
    ClipImagesAdopted {
        library_gen: u64,
        batch_id: u64,
        result: std::result::Result<AdoptBatchResult, String>,
    },
    /// 写出的 xml 路径。
    QuietDone(std::result::Result<PathBuf, String>),
    QuietLibraries(std::result::Result<(PathBuf, Vec<QuietLibrary>), String>),
    /// Obsidian 自动发现的库列表（只含当前存在的目录）。
    ObsidianVaults(Vec<fullfold_core::external_source::ObsidianVault>),
    /// Logseq / 思源本机登记候选发现结果（只含校验通过且去重后的目录）。
    ExternalPresetCandidates {
        preset: fullfold_core::external_presets::FolderPreset,
        result: std::result::Result<
            Vec<fullfold_core::external_registry::LocalPresetCandidate>,
            fullfold_core::external_registry::PresetDiscoveryError,
        >,
    },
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
    /// 外部 Folder 图片标签核对结果（携带来源+相对路径与代次，界面严格校验后采用）。
    ExternalFolderTagsResolved {
        library_root: PathBuf,
        repo_id: String,
        source_id: String,
        rel: String,
        generation: u64,
        result: std::result::Result<ExternalTagLookupOutcome, String>,
    },
    /// 外部 Folder 图片单图标签写入结果（失败时界面保留旧展示并提示）。
    ExternalFolderTagsEdited {
        batch_id: u64,
        library_root: PathBuf,
        repo_id: String,
        source_id: String,
        rel: String,
        tag: String,
        remove: bool,
        generation: u64,
        result: std::result::Result<ExternalTagWriteResult, String>,
    },
    /// 外部 Folder 跨目录标签筛选结果（轮次/标签/库根校验后采用，过期直接丢弃）。
    ExternalFolderTagsFiltered {
        library_root: PathBuf,
        round: u64,
        tags: Vec<String>,
        result: std::result::Result<Vec<ExternalFolderFilterHit>, String>,
    },
    /// 外部图片搜索结果（同一轮可先来已有索引首批、同步来源后再来更新，`complete` 标记末批）。
    ExternalSearchResults {
        library_root: PathBuf,
        generation: u64,
        round: u64,
        complete: bool,
        /// 本批成功同步的仓库 id；界面记录后后续请求不必重复扫盘。
        synced_repos: Vec<String>,
        result: std::result::Result<fullfold_core::external_search::ExternalSearchPage, String>,
    },
    /// Ctrl+K 搜索面板外部图片命中（可先来已有索引首批，同步来源后再来更新）。
    PanelExternalSearchResults {
        library_root: PathBuf,
        generation: u64,
        complete: bool,
        synced_repos: Vec<String>,
        offline_repos: Vec<String>,
        failed_repos: Vec<String>,
        result: std::result::Result<fullfold_core::external_search::ExternalSearchPage, String>,
    },
    /// 外部来源已验证标签计数（标签 → 图片数；空索引/无活跃来源时为空表）。
    ExternalTagCounts {
        library_root: PathBuf,
        generation: u64,
        result: std::result::Result<std::collections::HashMap<String, usize>, String>,
    },
    /// 外部搜索结果缩略图生成结果。
    ExternalThumb {
        id: ItemId,
        px: u32,
        generation: u64,
        path: std::result::Result<PathBuf, String>,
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
    /// Apple 照片当前屏自动补图结果。
    ApplePhotosAutoThumb {
        local_id: String,
        px: u32,
        generation: u64,
        result: AppleFetchOutcome,
    },
    /// Apple 照片高清预览结果。
    ApplePhotosPreview {
        local_id: String,
        generation: u64,
        result: AppleFetchOutcome,
        origin: ApplePreviewOrigin,
    },
    /// Apple 照片视频按需准备结果。
    ApplePhotosVideoPrepared {
        local_id: String,
        generation: u64,
        result: AppleFetchOutcome,
    },
    /// Apple 照片按需读取的用户相簿与「最近添加」快照。
    ApplePhotosAlbums {
        repo_id: String,
        generation: u64,
        epoch: u64,
        result: std::result::Result<fullfold_core::apple_photos::ApplePhotoAlbumsSnapshot, String>,
    },
    /// 当前资料库已导入（未删除）的 Apple 照片 `localIdentifier` 集合；查询失败保留错误而非空白。
    ApplePhotosImportedIds {
        library_root: PathBuf,
        generation: u64,
        result: std::result::Result<std::collections::HashSet<String>, String>,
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
    /// A4 PDF 导出完成：成功返回各篇最终路径，失败返回人话错误。
    PdfExportDone(std::result::Result<Vec<PathBuf>, String>),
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
        library_stamp: String,
        accepted: usize,
        duplicates: usize,
        kind: CaptureKind,
        /// 本次落库涉及的条目 ID（含强制重抓直落覆盖的旧条目）。
        items: Vec<ItemId>,
        /// 原始载荷带有强制重抓标记；重复命中时可能是原地覆盖。
        refresh: bool,
        /// 新落库条目中尚未就绪的视频槽位（用于开启「剪藏时自动离线下载」后按需触发）。
        videos: Vec<(ItemId, Vec<String>)>,
    },
    /// 检测到旧剪藏有更新或触发重抓：弹出差异与批注保留询问弹窗让用户选择覆盖或新建。
    RecapturePrompt {
        library_stamp: String,
        request_id: u64,
        item_version: String,
        item_id: ItemId,
        item_title: String,
        payload: CapturePayload,
        preview: fullfold_core::recapture::RecapturePreview,
    },
    /// 重抓覆盖或新建已执行完成。
    RecaptureApplied {
        library_stamp: String,
        request_id: u64,
        item_id: ItemId,
        choice: fullfold_core::recapture::RecaptureChoice,
        result: std::result::Result<CaptureReport, String>,
    },
    /// 视频秒存完成，扩展入口携带它的图库身份。
    VideoIntakeDone {
        library_stamp: Option<String>,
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
        /// 结构化取消标记：由后台按 `VideoError::Cancelled` 判定，不依赖界面语言文案。
        cancelled: bool,
    },
    /// 删除本地视频仅留封面完成（返回释放字节数与实际被删槽位）。
    VideoFileDeleted {
        id: ItemId,
        video_id: Option<String>,
        result: std::result::Result<fullfold_core::video::DeletedVideoFile, String>,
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
        request_id: u64, config: fullfold_core::net::ProxyConfig,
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
    /// 本地译文缓存读取结果。
    TranslationLoaded {
        request_id: u64,
        key: fullfold_core::translate::TranslationKey,
        result: std::result::Result<Vec<fullfold_core::translate::TranslationRecord>, String>,
    },
    /// 一批译文到达（成功带译文；失败带错误，供原地重试提示）。
    TranslationBatch {
        request_id: u64,
        key: fullfold_core::translate::TranslationKey,
        block_ids: Vec<String>,
        translations: Vec<String>,
        error: Option<String>,
    },
    /// 全文翻译任务结束。
    TranslationFinished {
        request_id: u64,
        key: fullfold_core::translate::TranslationKey,
        result: std::result::Result<TranslationRunSummary, String>,
    },
    /// 划词轻译结果。
    TranslationSelectionDone {
        request_id: u64,
        clip_id: ItemId,
        result: std::result::Result<fullfold_core::translate::SelectionTranslation, String>,
    },
    /// 测试连接结果。
    TranslationTestDone {
        request_id: u64,
        result: std::result::Result<String, String>,
    },
    /// 剪藏列表译题加载结果。
    TranslationTitlesLoaded {
        request_id: u64,
        target_lang: String,
        engine_key: String,
        titles: std::collections::HashMap<ItemId, String>,
    },
    /// 本地译文缓存占用。
    TranslationCacheInfo {
        request_id: u64,
        result: std::result::Result<u64, String>,
    },
    /// 清理译文缓存结果（释放字节）。
    TranslationCacheCleared {
        request_id: u64,
        result: std::result::Result<u64, String>,
    },
    /// 云同步状态读取完成。
    CloudSyncStatusDone { request_id: u64, library_stamp: String, result: std::result::Result<fullfold_core::CloudSyncStatus, String> },
    /// 云同步只读连接测试结果。
    CloudSyncTestDone { request_id: u64, library_stamp: String, result: std::result::Result<(), String> },
    /// 只读检查目标目录/云端图库结果。
    CloudSyncInspectDone { request_id: u64, library_stamp: String, result: std::result::Result<(fullfold_core::CloudSyncTargetInspection, fullfold_core::CloudSyncLocalSummary), String> },
    /// 当前本机图库云同步摘要扫描结果。
    CloudSyncLocalSummaryDone { request_id: u64, library_stamp: String, result: std::result::Result<fullfold_core::CloudSyncLocalSummary, String> },
    /// 待上传/被隔离条目有限清单。
    CloudSyncPendingDone { request_id: u64, library_stamp: String, result: std::result::Result<fullfold_core::CloudSyncPendingList, String> },
    /// 合并本机准备进度。
    CloudSyncMergeProgress { request_id: u64, library_stamp: String, progress: fullfold_core::CloudSyncMergeProgress },
    /// 合并预览完成（暂存合并库在 dest_root）。
    CloudSyncMergePreviewDone { request_id: u64, library_stamp: String, dest_root: PathBuf, dest_name: String, result: std::result::Result<fullfold_core::CloudSyncMergePreview, String> },
    /// 合并本机准备完成（仍未上传云端）。
    CloudSyncMergeApplyDone { request_id: u64, library_stamp: String, dest_root: PathBuf, result: std::result::Result<fullfold_core::CloudSyncMergeResult, String> },
    /// 云同步阶段进度（自动同步的 `request_id` 为 `None`）。
    CloudSyncProgress {
        library_stamp: String,
        request_id: Option<u64>,
        auto: bool,
        progress: fullfold_core::CloudSyncProgress,
        at: web_time::Instant,
    },
    /// 云同步一次运行完成（含自动有界重试提示）。
    CloudSyncRunDone {
        request_id: Option<u64>,
        library_stamp: String,
        library_id: Option<String>,
        action: fullfold_core::CloudSyncAction,
        auto: bool,
        retry: Option<crate::state::cloud_sync::CloudSyncRetryInfo>,
        auth_failed: bool,
        error_kind: Option<fullfold_core::CloudSyncErrorKind>,
        retry_after_ms: Option<u64>,
        result: std::result::Result<fullfold_core::CloudSyncSummary, String>,
    },
    /// 云同步冲突原稿列表读取完成。
    CloudSyncConflictsDone { request_id: u64, library_stamp: String, result: std::result::Result<Vec<fullfold_core::CloudSyncConflict>, String> },
    /// 云同步正文冲突副本只读文本读取完成。
    CloudSyncConflictBodyDone { request_id: u64, library_stamp: String, result: std::result::Result<String, String> },
    /// 云同步采用冲突原稿标题完成。
    CloudSyncResolveTitleDone { request_id: u64, library_stamp: String, item_id: ItemId, result: std::result::Result<Item, String> },
    /// 迁移 / 导出预检完成（迟到回包按请求号与库代次丢弃）。
    MigrationScanDone {
        request_id: u64,
        library_gen: u64,
        result: std::result::Result<crate::state::migration::MigrationScanView, String>,
    },
    /// 迁移 / 导出进度。
    MigrationProgress {
        request_id: u64,
        library_gen: u64,
        progress: crate::state::migration::MigrationProgressView,
    },
    /// 迁移 / 导出完成（取消时 `result.canceled = true`）。
    MigrationDone {
        request_id: u64,
        library_gen: u64,
        result: std::result::Result<crate::state::migration::MigrationResultView, String>,
    },
    Notice(String),
    Rescanned(std::result::Result<(), String>),
    /// 正文副表回填结束：`indexed` 为本次回填条数，`ms` 为总耗时。
    BodyBackfillDone {
        indexed: usize,
        ms: u64,
    },
    /// 主色元数据后台回填结束：`updated` 为本次重算条数，`ms` 为总耗时。
    PaletteBackfillDone {
        updated: usize,
        ms: u64,
    },
}

impl Msg {
    /// 取已落盘剪藏的图库身份。重复文章也可能更新已有条目的标签和目录。
    pub(crate) fn completed_capture_stamp(&self) -> Option<&str> {
        match self {
            Self::CaptureSaved {
                library_stamp,
                accepted,
                duplicates,
                kind,
                ..
            } if *accepted > 0 || (*kind == CaptureKind::Article && *duplicates > 0) => {
                Some(library_stamp)
            }
            Self::RecaptureApplied { library_stamp, result: Ok(_), .. } => Some(library_stamp),
            Self::VideoIntakeDone { library_stamp: Some(stamp), result: Ok(_) } => Some(stamp),
            _ => None,
        }
    }
}
