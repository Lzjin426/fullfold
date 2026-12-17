//! 后台消息枚举（从协议文件按职责拆出，保持 `bg::Msg` 导出不变）。

use super::*;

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
