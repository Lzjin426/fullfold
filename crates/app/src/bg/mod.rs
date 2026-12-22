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
pub(crate) use quiet_sync::quiet_doc_cli_args;
#[cfg(not(target_family = "wasm"))]
use quiet_sync::{quiet_import, quiet_push_notes, quiet_sync_scan, stage_xml_assets};

pub type SharedBackend = Arc<dyn Backend + Send + Sync>;

mod protocol;
mod protocol_msgs;
mod protocol_migration;
mod capture_identity;
pub use capture_identity::*;
pub use protocol::*;
pub use protocol_msgs::TrashReview;
pub use protocol_migration::*;
mod library_ops;
mod library_style_ops;
mod trash_ops;
mod patch_tag_batch;
pub(crate) mod media_notes_ops;
#[cfg(not(target_family = "wasm"))]
mod eagle_ops;
#[cfg(not(target_family = "wasm"))]
mod external_search_ops;
#[cfg(not(target_family = "wasm"))]
mod external_tag_ops;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod apple_import;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod apple_ops;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod apple_thumb;
#[cfg(not(target_family = "wasm"))]
mod apple_worker;
#[cfg(not(target_family = "wasm"))]
mod quiet_export_ops;
mod desktop_ops;
mod storage_usage_ops;
#[cfg(not(target_family = "wasm"))] mod translation_ops;
mod translation_types; pub use translation_types::{TranslationRunRequest, TranslationRunSummary};
#[cfg(not(target_family = "wasm"))]
mod external_count;
#[cfg(not(target_family = "wasm"))]
mod obsidian_export;
#[cfg(not(target_family = "wasm"))]
mod video_ops;
#[cfg(not(target_family = "wasm"))]
mod video_bridge_ops;
#[cfg(not(target_family = "wasm"))]
mod recapture_ops;
#[cfg(not(target_family = "wasm"))]
mod migration_ops;

/// 需要竖裁时返回 (top, height)；横向封面返回 None。
#[cfg(not(target_family = "wasm"))]
fn cover_band(width: u32, height: u32, aspect: f32) -> Option<(u32, u32)> {
    let band = ((width as f32 / aspect).round() as u32).clamp(1, height);
    (height > band + 1).then_some(((height - band) / 2, band))
}

fn err(e: CoreError) -> String {
    e.to_string()
}

/// 网页演示版应静默忽略的后台任务：旧库正文回填、扫描 / 探测 / 自动同步等
/// 非用户主动触发的任务。浏览器里没有对应执行环境，但绝不能把「不可用」当
/// 提示弹给用户（进入网页演示版后库挂载会自动发 BodyBackfill，误报即源于此）。
///
/// `SeedDevSamples` 在 wasm 目标下本身被编译期裁掉（只在桌面开发版构造），
/// 这里在它存在的桌面构建里也显式归入静默任务，防止未来放开 wasm 时回退。
pub(crate) fn web_silent_job(job: &Job) -> bool {
    if matches!(
        job,
        Job::BodyBackfill
            | Job::PaletteBackfill
            | Job::Rescan
            | Job::VideoEnginesStatus
            | Job::QuietSyncScan { .. }
            | Job::QuietSyncDoc { .. }
            | Job::QuietGalleryScan { .. }
            | Job::EagleCatalogDrop { .. }
            | Job::ExternalRepoCountScan { .. }
            | Job::QuietThumb { .. }
            | Job::ClipImageThumb { .. }
            | Job::ApplePhotosRequestPermission
            | Job::ApplePhotosCheck { .. }
            | Job::ApplePhotosAlbums { .. }
            | Job::ApplePhotosImportedIds { .. }
            | Job::ApplePhotosAutoThumb { .. }
            | Job::ApplePhotosPreview { .. }
            | Job::ApplePhotosVideoPrepare { .. }
            | Job::ApplePhotosImport { .. }
            | Job::QuietApplyRemote { .. }
            | Job::QuietPushNotes { .. }
            | Job::CleanupVideoPartials(_)
    ) {
        return true;
    }
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
    if matches!(job, Job::SeedDevSamples { .. }) {
        return true;
    }
    false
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
    /// 当前后台资料库代次：与界面 `MediaNotesState::library_generation` 对齐。
    library_generation: u64,
    shared: Arc<Mutex<Option<SharedBackend>>>,
    tx: MsgSink,
    #[cfg(not(target_family = "wasm"))]
    video_downloads: Arc<video_ops::VideoDownloadTracker>,
    #[cfg(not(target_family = "wasm"))]
    apple: apple_worker::ApplePool,
    #[cfg(not(target_family = "wasm"))]
    tag_cleanups: external_tag_ops::TagCleanupTracker,
    #[cfg(not(target_family = "wasm"))]
    eagle: eagle_ops::EagleCache,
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
            job @ Job::Open { .. } => self.run_library_ops(job),
            #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
            job @ Job::SeedDevSamples { .. } => self.run_library_ops(job),
            job @ Job::SetFake => self.run_library_ops(job),
            job @ Job::Query { .. } => self.run_library_ops(job),
            job @ Job::Counts(..) => self.run_library_ops(job),
            job @ Job::ApplePhotosImportedIds { .. } => self.run_library_ops(job),
            job @ Job::Tags(..) => self.run_library_ops(job),
            job @ (Job::Folders(..)
            | Job::GalleryDestinations { .. }
            | Job::QuickJumpDestinations { .. }) => self.run_library_ops(job),
            job @ Job::Item { .. } => self.run_library_ops(job),
            job @ Job::SearchPreviewDetail { .. } => self.run_library_ops(job),
            job @ Job::Items(..) => self.run_library_ops(job),
            job @ Job::Patch { .. } => self.run_library_ops(job),
            job @ Job::PatchMediaNotes { .. } => self.run_library_ops(job),
            job @ Job::PatchMany { .. } => self.run_library_ops(job),
            job @ (Job::RateSelection { .. } | Job::RefreshRatings { .. }) => self.run_library_ops(job),
            job @ Job::Trash(..) => self.run_library_ops(job),
            job @ Job::TrashTracked { .. } => self.run_library_ops(job),
            job @ Job::RestoreTracked { .. } => self.run_library_ops(job),
            job @ Job::Purge(..) => self.run_library_ops(job),
            job @ (Job::EmptyTrash { .. } | Job::RestoreAll { .. }) => self.run_library_ops(job),
            job @ Job::CreateFolder { .. } => self.run_library_ops(job),
            job @ Job::CreateTag { .. } => self.run_library_ops(job),
            job @ Job::DeleteTag { .. } => self.run_library_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ (Job::ExternalFolderTagsResolve { .. }
            | Job::ExternalFolderTagEdit { .. }
            | Job::ExternalFolderTagFilter { .. }
            | Job::ExternalFolderTagCleanup { .. }) => self.run_external_tag_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ (Job::ExternalSearch { .. }
            | Job::PanelExternalSearch { .. }
            | Job::ExternalThumb { .. }
            | Job::EagleCatalogDrop { .. }
            | Job::ExternalTagCounts { .. }) => self.run_external_search_ops(job),
            job @ Job::RenameFolder { .. } => self.run_library_ops(job),
            job @ Job::SetFolderColor { .. } => self.run_library_ops(job),
            job @ (Job::SetFolderStyle { .. } | Job::SetTagStyle { .. }) => {
                self.run_library_ops(job)
            }
            job @ Job::DeleteFolder(..) => self.run_library_ops(job),
            job @ Job::DeleteEmptyFolder { .. } => self.run_library_ops(job),
            job @ Job::PatchTagBatch { .. } => self.run_library_ops(job),
            job @ Job::MoveFolder { .. } => self.run_library_ops(job),
            job @ Job::ImportInto { .. } => self.run_library_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::Migration(_) => self.run_migration_ops(job),
            job @ (Job::StorageUsage
            | Job::StorageSafeClean { .. }
            | Job::ReleaseOfflineVideos { .. }) => self.run_storage_ops(job),
            job @ Job::Thumb { .. } => self.run_library_ops(job),
            job @ (Job::OriginalForPreview(..) | Job::OriginalForDrag(..)) => self.run_library_ops(job),
            job @ Job::CopyItems(..) => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::RevealInFinder(..) => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::OpenExternal(..) => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::OpenVideo(..) => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::Export { .. } => self.run_desktop_ops(job),
            job @ Job::ArticleMeta(..) => self.run_desktop_ops(job),
            job @ Job::ArticleDoc(..) => self.run_desktop_ops(job),
            job @ Job::ArticleFull(..) => self.run_desktop_ops(job),
            job @ (Job::ArticleImageStatuses { .. }
            | Job::AdoptArticleImage { .. }
            | Job::SaveArticleImageCopy { .. }
            | Job::RestoreAdoptedImage { .. }) => self.run_library_ops(job),
            job @ (Job::ClipImagesPage { .. }
            | Job::ClipImagesBackfill { .. }
            | Job::ClipImagesRetryUnreadable { .. }
            | Job::ItemSources { .. }
            | Job::AdoptClipImages { .. }) => self.run_library_ops(job),
            job @ Job::ClipImageThumb { .. } => self.run_library_ops(job),
            job @ Job::OpenUrl(..) => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ (Job::TranslationLoad { .. } | Job::TranslationRun { .. }
            | Job::TranslationSelection { .. } | Job::TranslationTest { .. } | Job::TranslationTitles { .. }
            | Job::TranslationCacheInfo { .. } | Job::TranslationCacheClear { .. }) => self.run_translation(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::OpenPath(..) => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::RevealPath { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::CopyQuietImage { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietLoadLibraries => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::ObsidianLoadVaults => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietGalleryScan { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::ExternalRepoCountScan { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietThumb { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ (Job::ApplePhotosRequestPermission
            | Job::ApplePhotosCheck { .. }
            | Job::ApplePhotosAlbums { .. }
            | Job::ApplePhotosAutoThumb { .. }
            | Job::ApplePhotosPreview { .. }
            | Job::ApplePhotosVideoPrepare { .. }
            | Job::ApplePhotosImport { .. }) => {
                apple_ops::run_job(&self.tx, self.backend.as_ref(), job);
            }
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietLoadFolders { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietCreateFolder { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietCliImport { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::ObsidianExport { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::ObsidianLoadFolders { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::ObsidianCreateFolder { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietSyncScan { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietSyncDoc { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietApplyRemote { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietPushNotes { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietOpenDoc { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietUnlink { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietVersions(..) => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietVersionRead { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietVersionRestore { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietSearchDocs { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietLinkDoc { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::QuietExport { .. } => self.run_desktop_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::SaveCapture { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::ApplyRecapture { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::VideoProbeAndSave { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::VideoBridgeIntake { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::VideoDownload { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::DeleteVideoFile { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::CleanupVideoPartials(_) => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::VideoEnginesStatus => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::VideoEnginesInstall { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::VideoEngineImport { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::ProxyTest { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::OpenItemFromBridge { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::BridgePairRequest { .. } => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ (Job::BodyBackfill | Job::PaletteBackfill) => self.run_video_ops(job),
            #[cfg(not(target_family = "wasm"))]
            job @ Job::Rescan => self.run_video_ops(job),
            #[cfg(target_family = "wasm")]
            _ => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("该操作在网页演示版不可用").into()));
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
/// 缩略图路径索引校验所需的源身份：库根、库 ID 与 core 实际用于缩略图的展示源文件。
#[cfg(not(target_family = "wasm"))]
fn thumb_hint_source(backend: &SharedBackend, id: &ItemId) -> Option<(PathBuf, String, PathBuf)> {
    let info = backend.info();
    let source = backend.preview_path(id).ok()?;
    Some((info.root, info.id, source))
}

/// 文章卡横幅裁剪输出路径：与源缩略图保持同一扩展名（透明封面 PNG 裁剪后仍保留 alpha）。
#[cfg(not(target_family = "wasm"))]
fn article_card_cover_path(path: &std::path::Path) -> PathBuf {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| matches!(*ext, "jpg" | "png"))
        .unwrap_or("jpg");
    path.with_file_name(format!(
        "{}-card512.{ext}",
        path.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "cover".into())
    ))
}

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
    let out = article_card_cover_path(path);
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
        let apple_pool = apple_worker::ApplePool::new(
            msg_tx.clone(),
            shared_backend.clone(),
            pending.clone(),
        );
        thread::Builder::new()
            .name("fullfold-bg".into())
            .spawn(move || {
                let mut worker = Worker {
                    backend: None,
                    library_generation: 0,
                    shared: shared2,
                    tx: msg_tx,
                    video_downloads: Arc::new(video_ops::VideoDownloadTracker::default()),
                    apple: apple_pool,
                    tag_cleanups: external_tag_ops::TagCleanupTracker::default(),
                    eagle: eagle_ops::EagleCache::default(),
                };
                while let Ok(job) = job_rx.recv() {
                    if apple_worker::should_offload(&job) {
                        worker.apple.submit(job);
                        continue;
                    }
                    worker.run(job);
                    pending2.fetch_sub(1, Ordering::Relaxed);
                }
            })
            .expect(crate::i18n::t("启动后台线程失败"));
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
            library_generation: 0,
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
        let web_quiet = crate::i18n::t("网页演示版不支持导出到 Quiet（演示专注图库与阅读体验）");
        // 后台静默任务直接 no-op：绝不能落到下面的兜底分支弹「该操作不可用」。
        if web_silent_job(job) {
            return true;
        }
        match job {
            Job::Open { .. } => {
                let _ = self
                    .tx
                    .send(Msg::Opened(Err(crate::i18n::t("网页演示版只有内置演示图库").into())));
            }
            Job::RevealInFinder(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持在文件管理器中定位").into()));
            }
            Job::OpenExternal(_) | Job::OpenVideo(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持用系统应用打开原图").into()));
            }
            Job::Export { .. } => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持导出原图").into()));
            }
            Job::OpenPath(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持打开本地文件").into()));
            }
            Job::QuietLoadLibraries => {
                let _ = self
                    .tx
                    .send(Msg::QuietLibraries(Err(web_quiet.into())));
            }
            Job::QuietLoadFolders { library_key, .. } => {
                let _ = self.tx.send(Msg::QuietFolders {
                    library_key: library_key.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::QuietCreateFolder {
                library,
                library_key,
                cli_library,
                ..
            } => {
                let _ = self.tx.send(Msg::QuietFolderCreated {
                    library: library.clone(),
                    library_key: library_key.clone(),
                    cli_library: cli_library.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::QuietCliImport { .. } => {
                let _ = self.tx.send(Msg::QuietCliDone(Err(web_quiet.into())));
            }
            Job::ObsidianExport { .. } => {
                let _ = self
                    .tx
                    .send(Msg::ObsidianExportDone(Err(web_quiet.into())));
            }
            Job::ObsidianLoadFolders { vault_root } => {
                let _ = self.tx.send(Msg::ObsidianFolders {
                    vault_root: vault_root.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::ObsidianCreateFolder { vault_root, .. } => {
                let _ = self.tx.send(Msg::ObsidianFolderCreated {
                    vault_root: vault_root.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::QuietExport { .. } => {
                let _ = self.tx.send(Msg::QuietDone(Err(web_quiet.into())));
            }
            Job::SaveCapture { reply, .. } => {
                let _ = reply.send(Err(crate::i18n::t("网页演示版不支持浏览器扩展捕获").into()));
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
    fn article_card_cover_keeps_png_extension_for_transparent_thumbnails() {
        let png = article_card_cover_path(std::path::Path::new(
            "/lib/.fullfold/cache/thumbs/v2-abc-1-512.png",
        ));
        assert_eq!(
            png.file_name().and_then(|n| n.to_str()),
            Some("v2-abc-1-512-card512.png")
        );
        let jpg = article_card_cover_path(std::path::Path::new(
            "/lib/.fullfold/cache/thumbs/v2-abc-1-512.jpg",
        ));
        assert_eq!(
            jpg.file_name().and_then(|n| n.to_str()),
            Some("v2-abc-1-512-card512.jpg")
        );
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
    fn web_silent_jobs_never_emit_unavailable_notice() {
        // 网页演示版 wasm 分支的 `_ => Notice("该操作在网页演示版不可用")` 绝不能
        // 接住这些自动/探测类后台任务：它们在 run_web 最前面被显式 no-op。
        let silent = [
            Job::BodyBackfill,
            Job::PaletteBackfill,
            Job::Rescan,
            Job::VideoEnginesStatus,
            Job::QuietSyncScan { sync_gen: 1 },
            Job::QuietSyncDoc {
                id: "item-1".into(),
                manual: false,
                sync_gen: 1,
            },
            Job::QuietGalleryScan {
                repo_id: "repo-1".into(),
                generation: 1,
                root: PathBuf::from("/tmp/quiet"),
                cache: PathBuf::from("/tmp/cache"),
                kind: fullfold_core::config::settings::ExternalRepoKind::Quiet,
                force_reload: false,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            Job::QuietThumb {
                source: PathBuf::from("/tmp/a.png"),
                px: 256,
                cache_root: PathBuf::from("/tmp/cache"),
                generation: 1,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            Job::QuietApplyRemote {
                id: "item-1".into(),
            },
            Job::QuietPushNotes {
                id: "item-1".into(),
                enqueue: Vec::new(),
            },
        ];
        for (index, job) in silent.iter().enumerate() {
            assert!(
                web_silent_job(job),
                "后台静默任务 #{index} 不应弹「该操作在网页演示版不可用」"
            );
        }
        #[cfg(fullfold_dev_edition)]
        assert!(
            web_silent_job(&Job::SeedDevSamples { ffmpeg: None }),
            "开发版样例播种在网页版也必须静默"
        );

        // 用户显式触发的桌面动作仍走各自的「不支持」提示，不被误吞成 no-op。
        assert!(!web_silent_job(&Job::RevealInFinder("item-1".into())));
        assert!(!web_silent_job(&Job::Export {
            ids: vec!["item-1".into()],
            dest_dir: PathBuf::from("/tmp/out"),
        }));
        assert!(!web_silent_job(&Job::VideoDownload {
            id: "item-1".into(),
            video_id: None,
            key_video_id: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            cookie: None,
            cookies: Vec::new(),
            force: false,
        }));
    }
}
