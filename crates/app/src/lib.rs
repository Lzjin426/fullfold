#![recursion_limit = "2048"]
// 注意：Windows 的 GUI 子系统属性只对二进制 crate 入口生效，必须写在 `main.rs`，
// 写在这里完全无效（历史上曾因此导致 Windows 产物仍是控制台子系统，双击弹黑窗）。

//! Fullfold（tuxia）界面。
//!
//! 桌面（GPUI 原生后端）与网页演示（GPUI wasm 后端）共用同一套界面代码：
//! 所有 backend 调用走 `bg` 后台执行器，UI 只收发消息；
//! 全出血 Resurf 风格三栏布局 + 跨平台原生适配 + 完整拖拽归类/右键菜单/快捷键/高清预览闭环。
//! 平台只读能力（文件系统、SQLite、原生 WebView、自动更新、本地桥）在
//! `target_family = "wasm"` 下替换为内存实现或安全空桩，界面代码两侧一致。

macro_rules! cloud_note_local_change {
    ($app:expr, $cx:expr) => { #[cfg(not(target_family = "wasm"))] $app.cloud_sync_note_local_change($cx); };
}
mod api;
mod animated_images;
mod app;
#[doc(hidden)]
pub mod bg;
mod boot_perf;
mod clipboard;
#[cfg(not(target_family = "wasm"))]
mod clipboard_image;
mod clipboard_text;
mod crash_report;
mod crash_scrub;
mod color_space;
mod copy_for_ai;
#[cfg(feature = "devtools")]
mod devtools;
mod edition;
#[doc(hidden)]
pub mod error_copy;
mod extension_version;
mod fake;
mod feedback;
mod hotkey;
mod hover_intent;
mod icon_catalog;
#[doc(hidden)]
pub mod i18n;
mod image_adopt;
mod image_cache;
mod inspector_pref;
mod keymap;
mod logging;
mod macos_reopen;
mod masonry;
mod math;
mod media_sniff;
mod motion;
mod native_glass;
mod obsidian_cli;
mod overlay_pos;
mod palette;
mod pick;
#[doc(hidden)]
pub mod platform;
mod quicklook_blur;
mod quicklook_glass;
#[doc(hidden)]
pub mod quiet_cli;
mod reader_frames;
mod reader_images;
mod settings;
mod state;
mod telemetry;
mod transparency;
#[doc(hidden)]
pub use platform::webview as snapshot_webview;
mod ui;
#[doc(hidden)]
pub mod update;
#[doc(hidden)]
#[cfg(not(target_family = "wasm"))]
pub mod update_install;
mod version;
#[cfg(not(target_family = "wasm"))]
mod video_bridge;
#[cfg(not(target_family = "wasm"))]
mod video_extras;
mod video_intake;
#[cfg(target_family = "wasm")]
pub mod web;
#[cfg(any(target_family = "wasm", test))]
mod web_demo;
#[cfg(target_family = "wasm")]
mod web_scene;
mod whats_new;
mod window_state;

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollbarHandle;
use gpui_kit::component::{Theme, ThemeMode, VirtualListScrollHandle, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use api::*;
use bg::{Bg, Job, Msg};
use motion::*;
use palette::Palette;
use palette::alpha_mul;
use settings::Settings;
use ui::card_exit::CardExitTracker;
use ui::skeleton::DelayedLoading;
use ui::widgets::icon_el;

pub(crate) const SIDEBAR_W: f32 = fullfold_core::config::typography::SIDEBAR_WIDTH_DEFAULT as f32;
pub(crate) const SIDEBAR_MIN_W: f32 = fullfold_core::config::typography::SIDEBAR_WIDTH_MIN as f32;
pub(crate) const SIDEBAR_MAX_W: f32 = fullfold_core::config::typography::SIDEBAR_WIDTH_MAX as f32;
/// 剪藏三栏模式中栏默认宽度与可拖动范围
pub(crate) const CLIP_FEED_W: f32 =
    fullfold_core::config::typography::CLIP_FEED_WIDTH_DEFAULT as f32;
pub(crate) const CLIP_FEED_MIN_W: f32 =
    fullfold_core::config::typography::CLIP_FEED_WIDTH_MIN as f32;
pub(crate) const CLIP_FEED_MAX_W: f32 =
    fullfold_core::config::typography::CLIP_FEED_WIDTH_MAX as f32;
pub(crate) const CLIP_PAD_X: f32 = fullfold_core::config::typography::CLIP_PAD_X;
pub(crate) const CLIP_CARD_GAP: f32 = 12.0;
/// 剪藏卡片右侧留 1px 抗锯齿余量，选中态 1px 描边不被滚动容器裁掉。
pub(crate) const CLIP_CARD_EDGE_GUTTER: f32 = fullfold_core::config::typography::CLIP_CARD_EDGE_GUTTER;
/// macOS 红绿灯右侧水平安全区（macOS 26 液态玻璃 14pt 红绿灯收起侧栏间距）
pub(crate) const MAC_TRAFFIC_LIGHT_SAFE_W: f32 = 92.0;
pub(crate) const INSPECTOR_W: f32 =
    fullfold_core::config::typography::INSPECTOR_WIDTH_DEFAULT as f32;
/// Windows/Linux 自绘窗口控制区预留宽度（3 × 36px + 分组线与留白）。
pub(crate) const WINDOW_CONTROLS_W: f32 = 124.0;
pub(crate) const MASONRY_BAND: f32 = 800.0;
pub(crate) const GRID_GAP: f32 = 12.0;
pub(crate) const GRID_PAD_X: f32 = 16.0;
pub(crate) const TOP_SAFE_H: f32 = 56.0;
pub(crate) const BOTTOM_SAFE_H: f32 = 72.0;
/// 就地搜索输入去抖毫秒数；面板另有自己的去抖常量。
pub(crate) const SEARCH_DEBOUNCE_MS: u64 = 160;

pub(crate) use state::navigation::*;
pub use state::navigation::{CardPos, Conditions, NavSnap};

pub(crate) use ui::shared::drag_ghost::*;

pub(crate) use state::dialog_kind::DialogKind;
pub(crate) use state::models::*;

pub(crate) struct AppView {
    toolbar_search_focus: FocusHandle,
    collection_focus: FocusHandle,
    sidebar_focus: FocusHandle,
    sidebar_focus_index: usize,
    sidebar_focus_scroll: ScrollHandle,
    reader_find_focus: FocusHandle,
    inspector_focus: FocusHandle,
    inspector_focus_scroll: ScrollHandle,
    pub palette: Palette,
    pub theme_pref: ThemePref,

    pub bg: Bg,
    pub is_fake: bool,
    /// 仅 `FULLFOLD_FAKE=1` 的 FakeBackend；`FULLFOLD_DEMO_LIB` 打开真实库时仍为 false。
    pub fake_backend: bool,
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
    pub(crate) controls_gallery: Option<ui::controls_gallery::Gallery>,
    /// 官网首屏 iframe 是否在视口内（IntersectionObserver 经 postMessage 传入）。
    /// `false` 时暂停动画帧回路与新缩略图加载；桌面端恒为 `true`。
    pub web_demo_visible: bool,
    /// 自动化宣发场景（由 `FULLFOLD_SHOWCASE_SCENE` 指定），触发一次后清空。
    pub showcase_scene: Option<String>,
    pub lib: Option<LibraryInfo>,
    pub welcome: Option<Welcome>,
    /// 切库卡片封面的异步缓存与右键重扫菜单（按图库无关的界面临时状态）。
    pub onboarding_switch: ui::onboarding_switch::SwitchUiState,
    /// 素材缓存与待释放资源。
    pub library: state::library::LibraryState,
    pub space: AppSpace,
    pub clip_focus_mode: bool,
    pub clip_reader: Option<ui::reader_pane::ClipReaderState>,
    /// 阅读器未提交批注草稿（按资料库/文章/选段隔离，跨切文/切库保留、不静默落盘）。
    pub(crate) annotation_drafts: ui::reader_pane::annotations::drafts::AnnotationDraftStore,
    pub translation: state::translation::TranslationState,
    /// 云同步状态（M3a 后台管线；设置页/阅读器 UI 由后续里程碑消费）。
    #[cfg(not(target_family = "wasm"))]
    pub cloud_sync: state::cloud_sync::CloudSyncState,
    /// 正文配图加入图库的跨文章流程状态（库代次隔离 / 待定位条目）。
    pub image_adopt_flow: crate::image_adopt::AdoptFlowState,
    /// 图库评分的在飞请求、逐项最新序号与失败回读状态。
    pub rating_flow: crate::app::rating::RatingFlowState,
    /// 图库侧栏「剪藏配图」派生目录、批量采纳与出处缓存。
    pub clip_images: state::clip_images::ClipImagesState,
    /// 阅读区「网页快照」的原生内嵌 WebView 宿主（懒创建，空闲 30s 释放）。
    pub snapshot_webview: snapshot_webview::SnapshotHost,
    /// Quiet 导出和同步状态。
    pub quiet_integration: state::quiet_integration::QuietIntegrationState,
    /// 图库迁移与整库导出共享状态（弹窗与设置页共用）。
    pub migration: state::migration::MigrationState,
    /// 导航、筛选与搜索状态。
    pub navigation: state::nav_filter::NavFilterState,

    /// 素材列表、选择与布局状态。
    pub collection: state::collection::CollectionState,

    /// 窗格尺寸与检查器状态。
    pub chrome: state::chrome::ChromeState,

    /// 仅 devtools 构建：状态文件 / 命令文件 / 矩形探针枢纽。
    #[cfg(feature = "devtools")]
    pub devtools_hub: devtools::DevHub,
    /// 仅 devtools 构建：最近一帧的窗口缩放因子（写状态文件用）。
    #[cfg(feature = "devtools")]
    pub dev_scale: f32,
    /// 仅 devtools 构建：界面状态已变化、待触发一次节流状态重写。
    #[cfg(feature = "devtools")]
    pub dev_dirty: bool,
    /// 仅 devtools 构建：阅读正文列表最近一次滚动回调的首个可见块下标。
    #[cfg(feature = "devtools")]
    pub dev_toc_scroll_start: Option<usize>,

    /// 动画与加载状态。
    pub presentation: state::presentation::PresentationState,

    /// 弹窗与预览状态。
    pub modal: state::modal::ModalState,
    /// 媒体标注（图片坐标标注 / 视频时间线笔记）的瞬态面板、草稿与挂起保存。
    pub media_notes: state::media_notes::MediaNotesState,
    /// 正常退出协调器：⌘Q / 系统正常终止 / 关窗共用同一异步闸门（可取消、可重试）。
    pub exit: crate::app::exit_guard::ExitController,
    /// 更新安装/重启的退出门禁状态（放行前零副作用、重复请求至多启动一次）。
    pub update_restart: crate::app::update_restart::UpdateRestartFlow,
    /// Quiet 图库状态。
    pub quiet: state::quiet::QuietState,
    /// 外部图片搜索结果状态（本机文件夹 / Quiet / Obsidian）。
    pub external_search: state::external_search::ExternalSearchState,
    /// 灯箱刚打开：等下一帧把键盘焦点收回 GPUI（原生 WebView 被隐藏后 Esc 才能到达）。
    snapshot_preview_focus_pending: bool,
    /// QuickLook 打开瞬间冻结的软件画面（Windows 真实抓帧；其它平台为 None）。
    pub quicklook_backdrop: Option<quicklook_blur::Backdrop>,
    pub reader: Option<ReaderState>,
    /// 本地桥句柄；打开库后启动，换库/退出时 drop 停止。
    pub bridge: Option<fullfold_bridge::BridgeHandle>,
    /// 桥启动失败原因（端口全占用等），显示在「设置 → 浏览器扩展」里。
    pub bridge_error: Option<String>,
    /// iCloud 照片底栏缩略图大小滑块（与 tile_scale 双向同步）。
    pub apple_zoom_slider: Entity<gpui_kit::component::slider::SliderState>,
    /// 设置、快捷键和窗口位置状态。
    pub window_controls: state::window_controls::WindowControlsState,
    /// 「设置 → 浏览器扩展」里配对卡的「已连接」缓存与上次检查时间。
    pub pair_connected: bool,
    pub pair_conn_at: Option<Instant>,
    /// 桥的 StatusProvider 共享快照（库 ID + 收件箱数）。
    pub bridge_status: std::sync::Arc<std::sync::Mutex<fullfold_bridge::BridgeStatus>>,
    /// 启动时读到的按浏览器插件上报（桥未启动时设置页仍有内容可展示）。
    pub extension_reports: Vec<fullfold_bridge::ExtensionBrowserReport>,
    /// 文章卡元数据缓存；`None` 表示加载失败（不再重试）。
    pub article_meta: HashMap<ItemId, Option<ArticleMeta>>,
    pub article_meta_pending: HashSet<ItemId>,
    /// 视频下载和引擎状态。
    pub video: state::video::VideoState,
    /// 多步撤销栈（Cmd/Ctrl+Z）：删除进回收站与批量状态变更都记录在此。
    pub undo_stack: Vec<UndoAction>,
    /// 纯图标顶栏的悬停意图状态机（500ms 首次等待 / 0ms 相邻切换 / 400ms 宽限）。
    pub hover_intent: hover_intent::HoverIntent,
    /// 桌面端两级提示：顶部 Toast + 右上角持久通知卡。
    pub notices: ui::notifications::NoticeCenter,
    /// 方案 A：插件请求自动连接时的顶部温和确认条（不抢焦点）。
    pub pair_prompt: Option<ui::notifications::PairPrompt>,
    /// 顶部配对确认条计时代次：旧计时器不得误清后来展示的新请求。
    pub pair_prompt_timer: ui::notifications::PairPromptTimer,
    /// 剪贴板图片识别提示：仅前台激活时检测，右上角轻浮条询问是否加入收件箱。
    pub clipboard_prompt: state::clipboard_prompt::ClipboardPromptState,
    /// 编辑、导入与临时交互状态。
    pub interaction: state::interaction::InteractionState,
    /// 独立单图对照窗登记表（随主窗关闭 / 切换资料库统一清理）。
    pub compare_windows: ui::compare_window::CompareWindowRegistry,
    /// 独立阅读窗会话与登记表（主窗恒 `None`；去重唤前 / 跨窗广播 / 关窗清理）。
    pub reader_popout: Option<ui::reader_popout::PopoutWindowState>, pub popout_windows: ui::reader_popout::PopoutWindowRegistry,

    pub query_gen: u64,
    pub query_clear_on_apply: bool,
    pub pending_deleted_folder: Option<FolderId>,
    pub pending_created_tag: Option<String>,
    pub pending_created_tag_scope: ScopeFilter,
    pub pending_deleted_tag: Option<String>,
    /// 图库删标后外部关联清理的有效期/重试状态（UI 侧，与后台 tracker 对账）。
    pub tag_cleanup: state::tag_cleanup::TagCleanupState,

    pub grid_focus: FocusHandle,
    /// 确认类弹窗没有输入框，需要把焦点放到弹窗壳上，Esc/Enter 才能稳定到达。
    pub dialog_focus: FocusHandle,
    pub danger_focus: FocusHandle,
    /// 设置页「管理视频…」触发按钮与离线视频管理弹窗（含确认层）的焦点句柄。
    pub manage_videos_focus: FocusHandle,
    pub video_manager_focus: FocusHandle,
    pub video_manager_primary_focus: FocusHandle,
    pub video_manager_cancel_focus: FocusHandle,
    pub video_manager_danger_focus: FocusHandle, pub exit_draft_return_focus: FocusHandle, pub exit_draft_discard_focus: FocusHandle,
    /// 云同步版本历史弹窗（M3c）与触发按钮焦点句柄：抓焦、Tab 层内循环与关闭还焦。
    pub cloud_history_focus_close: FocusHandle, pub cloud_history_focus_restore: FocusHandle, pub cloud_history_focus_list: FocusHandle, pub cloud_history_reader_focus: FocusHandle, pub cloud_history_settings_focus: FocusHandle,
    focused_once: bool,

    pub perf_on: bool,
    pub frame_dts: VecDeque<Duration>,
    pub frames_since_report: usize,

    /// 更新与版本历史状态。
    pub updates: state::update::UpdateState,
    /// 设置 → 意见反馈草稿、提交回执与「我的反馈」缓存。
    pub feedback: state::feedback::FeedbackState,
    /// 「存储与数据」页只读磁盘占用明细（方案 A）。
    pub storage_usage: Option<fullfold_core::DiskSpaceReport>,
    pub storage_pending: bool,
    /// 「存储与数据」页：明细展开、安全清理在途与危险二次确认状态。
    pub storage: state::storage::StorageUiState,
    /// 启动闪退兜底：待用户选择是否发送的最近一次崩溃摘要。
    pub crash: state::crash::CrashNoticeState,
    /// 「连接」页 Quiet.md 目标卡片是否展开配置。
    /// 连接与 Agent 页探测缓存：Quiet CLI 与自带 fullfold-cli（避免每帧扫 PATH）。
    pub quiet_bin_cache: Option<Option<PathBuf>>,
    pub cli_bin_cache: Option<Option<PathBuf>>,
    /// 设置 → 高级 → 网络代理的手动地址 / 端口输入框（懒创建，避免每帧重建输入状态）。
    pub proxy_host_input: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
    pub proxy_port_input: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
    /// 手动代理地址/端口校验失败的原地提示（i18n 键）。
    pub proxy_input_error: Option<&'static str>,

    subscriptions: Vec<Subscription>,
    pub settings: Settings,
    pub viewport_w: f32,
    pub viewport_h: f32,
    /// macOS 原生 `NSGlassEffectView` 液态玻璃侧栏句柄。
    native_glass: native_glass::NativeSidebarGlass,
    /// macOS 空格快看原生虚化背板。
    quicklook_glass: quicklook_glass::NativeQuicklookBlur,
    /// macOS 实况照片原生播放视图宿主（PHLivePhotoView）。
    apple_live_view: platform::apple_photos::AppleLivePhotoView,
    boot: Instant,
    ready_logged: bool,
    /// 开发版测试样例自动播种状态（devtools 状态文件 / E2E 等待用）。
    #[cfg(any(
        all(fullfold_dev_edition, not(target_family = "wasm")),
        feature = "devtools"
    ))]
    dev_samples_state: &'static str,
}

/// 下载线程 → 界面的事件：进度/校验事件与最终结果共用一条通道。
enum UpdateDownloadMsg {
    Event(update::DownloadEvent),
    Done(std::result::Result<PathBuf, update::DownloadFailure>),
}

/// devtools / 截图专用：用 `FULLFOLD_UPDATE_SCENE` 把更新状态钉在某个场景，
/// 不联网、不安装，仅用于核对浅色/深色下的圆徽、轻浮卡与设置页视觉。
#[cfg(feature = "devtools")]
fn demo_update_state() -> Option<update::State> {
    let scene = std::env::var("FULLFOLD_UPDATE_SCENE").ok()?;
    let offer = update::Offer {
        version: "0.1.3".to_string(),
        tag: "v0.1.3".to_string(),
        asset: update::Asset {
            name: "Fullfold-v0.1.3-windows-x64-setup.exe".to_string(),
            url: "https://example.invalid/setup.exe".to_string(),
            size: Some(41_943_040),
        },
        sums_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        notes: None,
        page_url: None,
    };
    let installer = PathBuf::from(
        "C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v0.1.3-windows-x64-setup.exe",
    );
    match scene.trim().to_ascii_lowercase().as_str() {
        "current" => Some(update::State::Current),
        "available" => Some(update::State::Available(offer)),
        "downloading" => Some(update::State::Downloading {
            offer,
            // 约 64%：对齐轻量进度圆环的视觉验收样例。
            received: 26_843_546,
            total: Some(41_943_040),
        }),
        "verifying" => Some(update::State::Verifying { offer }),
        "ask" | "staged" | "staged-ask" => Some(update::State::Staged {
            version: "0.1.3".to_string(),
            path: installer,
        }),
        "ready" => Some(update::State::Ready {
            version: "0.1.3".to_string(),
            path: installer,
        }),
        "installing" => Some(update::State::Installing {
            version: "0.1.3".to_string(),
            path: installer,
        }),
        "restarting" => Some(update::State::Restarting {
            version: "0.1.3".to_string(),
        }),
        "failed" | "failed-details" => Some(update::State::Failed(
            "连接更新服务器超时：Network Error: timed out connecting to update server".to_string(),
        )),
        "install-failed" | "install-failed-details" => Some(update::State::InstallFailed {
            version: "0.1.3".to_string(),
            path: installer,
            message: "无法启动安装程序（可能被系统拦截）".to_string(),
        }),
        _ => None,
    }
}

impl AppView {
    // ---------- 消息处理 ----------

    fn pump_bg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Ok(msg) = self.bg.rx.try_recv() {
            self.handle_msg(msg, window, cx);
        }
    }

    fn handle_msg(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            #[cfg(not(target_family = "wasm"))] Msg::CloudSync(msg) => self.handle_cloud_sync_message(msg, cx),
            msg @ (Msg::TranslationLoaded { .. } | Msg::TranslationBatch { .. } | Msg::TranslationFinished { .. } | Msg::TranslationSelectionDone { .. } | Msg::TranslationTestDone { .. } | Msg::TranslationTitlesLoaded { .. } | Msg::TranslationCacheInfo { .. } | Msg::TranslationCacheCleared { .. }) => self.handle_translation_message(msg, cx),
            #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
            msg @ Msg::DevSamples(..) => self.handle_library_message(msg, window, cx),
            msg @ (Msg::TagDeletePartial { .. } | Msg::ExternalFolderTagCleanupDone { .. }) => {
                self.handle_tag_cleanup_message(msg, cx)
            }
            msg @ (Msg::ClipImagesPage { .. }
            | Msg::ClipImagesBackfill { .. }
            | Msg::ClipImagesRetryUnreadable { .. }
            | Msg::ClipImageThumb { .. }
            | Msg::ItemSources { .. }
            | Msg::ClipImagesAdopted { .. }) => self.handle_clip_images_message(msg, cx),
            Msg::MediaNotesPatched {
                id,
                library_gen,
                target,
                request_id,
                result,
            } => self.handle_media_notes_patched(
                id,
                library_gen,
                target,
                request_id,
                result,
                window,
                cx,
            ),
            Msg::MediaNotesDeleteCaptured {
                id,
                library_gen,
                target,
                request_id,
                snapshot,
            } => self.media_notes.record_delete_capture(
                library_gen,
                id,
                target,
                request_id,
                snapshot,
            ),
            msg @ (Msg::StorageUsage { .. } | Msg::StorageSafeCleanDone { .. }) => {
                self.handle_storage_message(msg, cx)
            }
            msg @ (Msg::MigrationScanDone { .. }
            | Msg::MigrationProgress { .. }
            | Msg::MigrationDone { .. }) => self.handle_migration_message(msg, cx),
            Msg::VideoReleaseDone {
                stamp,
                request_id,
                result,
            } => self.handle_video_release_done(&stamp, request_id, result, window, cx),
            msg @ (Msg::Opened(..)
            | Msg::Query { .. }
            | Msg::ExternalSearchResults { .. }
            | Msg::PanelExternalSearchResults { .. }
            | Msg::ExternalTagCounts { .. }
            | Msg::ExternalThumb { .. }
            | Msg::Counts(..)
            | Msg::Tags(..)
            | Msg::Folders(..)
            | Msg::QuickJumpDestinations { .. }
            | Msg::Item { .. }
            | Msg::SearchPreviewDetail { .. }
            | Msg::ArticleMeta { .. }
            | Msg::ArticleDoc { .. }
            | Msg::ArticleFull { .. }
            | Msg::ArticleImageStatuses { .. }
            | Msg::ArticleImageAdopted { .. }
            | Msg::ArticleImageRestored { .. }
            | Msg::RatingSaved { .. }
            | Msg::RatingsRefreshed { .. }) => self.handle_library_message(msg, window, cx),
            Msg::FolderCreated {
                library_root,
                result,
            } => {
                let changed = result.is_ok();
                self.handle_folder_created(library_root, result, cx);
                if changed { cloud_note_local_change!(self, cx); }
            }
            Msg::FolderUndoDone {
                id,
                library_root,
                result,
            } => {
                let changed = result.is_ok();
                self.handle_folder_undo_done(id, library_root, result, cx);
                if changed { cloud_note_local_change!(self, cx); }
            }
            Msg::TagBatchDone {
                batch_id,
                library_root,
                succeeded,
                failed,
            } => {
                let changed = !succeeded.is_empty();
                self.handle_tag_batch_done(batch_id, library_root, succeeded, failed, cx);
                if changed { cloud_note_local_change!(self, cx); }
            }
            Msg::GalleryDestinations { stamp, request_id, result } => {
                self.receive_batch_folders(stamp, request_id, result, cx);
            }
            Msg::TrashReview { stamp, request_id, result } => {
                self.handle_trash_review(stamp, request_id, result, cx);
            }
            Msg::TrashOpDone {
                empty_trash,
                library_root,
                deleted,
                failed,
                error,
            } => {
                let changed = !deleted.is_empty();
                self.broadcast_reader_purged(&deleted, cx);
                if empty_trash {
                    self.handle_empty_trash_done_outcome(library_root, deleted, failed, error, cx);
                } else {
                    self.handle_purge_done(library_root, deleted, failed, error, cx);
                }
                if changed { cloud_note_local_change!(self, cx); }
            }
            msg @ (Msg::OpDone { .. } | Msg::TrashRestoreDone { .. }) => {
                self.handle_activity_message(msg, window, cx)
            }
            msg @ (Msg::ObsidianExportProgress { .. }
            | Msg::ObsidianExportDone(..)
            | Msg::ObsidianFolders { .. }
            | Msg::ObsidianFolderCreated { .. }) => {
                self.handle_obsidian_activity_message(msg, window, cx)
            }
            Msg::ApplePhotosAlbums {
                repo_id,
                generation,
                epoch,
                result,
            } => {
                self.apply_apple_albums_result(repo_id, generation, epoch, result, cx);
            }
            Msg::ApplePhotosImportedIds {
                library_root,
                generation,
                result,
            } => {
                self.apply_apple_imported_ids(library_root, generation, result, cx);
            }
            msg @ (Msg::QuietDone(..)
            | Msg::QuietLibraries(..)
            | Msg::ObsidianVaults(..)
            | Msg::QuietGalleryScanned { .. }
            | Msg::ExternalRepoCountScanned { .. }
            | Msg::QuietGalleryProgress { .. }
            | Msg::QuietGalleryCanceled { .. }
            | Msg::QuietThumb { .. }
            | Msg::ExternalFolderTagsResolved { .. }
            | Msg::ExternalFolderTagsEdited { .. }
            | Msg::ExternalFolderTagsFiltered { .. }
            | Msg::ApplePhotosStatus(..)
            | Msg::ApplePhotosChecked { .. }
            | Msg::ApplePhotosRead { .. }
            | Msg::ApplePhotosAutoThumb { .. }
            | Msg::ApplePhotosPreview { .. }
            | Msg::ApplePhotosVideoPrepared { .. }
            | Msg::QuietFolders { .. }
            | Msg::QuietFolderCreated { .. }
            | Msg::QuietCliDone(..)
            | Msg::QuietSyncItem { .. }
            | Msg::QuietScanDone { .. }
            | Msg::QuietNotesPushed { .. }
            | Msg::QuietUnlinked { .. }
            | Msg::QuietVersions { .. }
            | Msg::QuietVersionContent { .. }
            | Msg::QuietVersionRestored { .. }
            | Msg::QuietRemoteApplied { .. }
            | Msg::QuietDocsFound { .. }
            | Msg::QuietDocLinked { .. }
            | Msg::QuietImportProgress { .. }
            | Msg::CaptureSaved { .. }
            | Msg::VideoIntakeDone { .. }
            | Msg::VideoIntakeFailed { .. }
            | Msg::VideoEngineRequired { .. }
            | Msg::VideoDownloadProgress { .. }
            | Msg::VideoDownloadDone { .. }
            | Msg::VideoFileDeleted { .. }
            | Msg::VideoCloseCleanupDone { .. }
            | Msg::VideoEnginesReport { .. }
            | Msg::VideoEngineProgress { .. }
            | Msg::VideoEngineInstalled { .. }
            | Msg::VideoEngineImported { .. }
            | Msg::ProxyTestResult { .. }
            | Msg::BridgeOpenItem { .. }
            | Msg::BridgePairRequest { .. }
            | Msg::Items(..)
            | Msg::Patched { .. }
            | Msg::ImportProgress(..)
            | Msg::ImportDone(..)
            | Msg::Thumb { .. }
            | Msg::OriginalPath { .. }
            | Msg::CopyReady { .. }
            | Msg::Notice(..)
            | Msg::Rescanned(..)
            | Msg::BodyBackfillDone { .. }
            | Msg::PaletteBackfillDone { .. }
            | Msg::RecapturePrompt { .. }
            | Msg::RecaptureApplied { .. }) => self.handle_activity_message(msg, window, cx),
        }
        #[cfg(feature = "devtools")]
        devtools::touch_state(self, cx);
        cx.notify();
    }
}

fn resolve_palette(pref: ThemePref, cx: &mut App) -> Palette {
    let dark = match pref {
        ThemePref::Light => false,
        ThemePref::Dark => true,
        ThemePref::System => Theme::global(cx).is_dark(),
    };
    if dark {
        Palette::dark()
    } else {
        Palette::light()
    }
}

/// URL → 站点名（委托 `fullfold_core::sites::display_site_name` 唯一真相源）。
pub(crate) fn site_name(url: Option<&str>) -> Option<String> {
    fullfold_core::sites::display_site_name(url)
}

/// 把正文 Markdown 中的本地图片目的地（`files/...`）改成绝对 `file:///` 路径。
fn absolutize_markdown_images(markdown: &str, dir: &std::path::Path) -> String {
    let base = clipboard::file_url(dir);
    let base = base.trim_end_matches('/');
    markdown
        .replace("](<files/", &format!("](<{base}/files/"))
        .replace("](files/", &format!("]({base}/files/"))
        .replace("src=\"files/", &format!("src=\"{base}/files/"))
        .replace("src='files/", &format!("src='{base}/files/"))
}

fn apply_theme(pref: ThemePref, cx: &mut App) {
    match pref {
        ThemePref::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemePref::Dark => Theme::change(ThemeMode::Dark, None, cx),
        ThemePref::System => Theme::sync_system_appearance(None, cx),
    }
    let p = resolve_palette(pref, cx);
    #[cfg(target_family = "wasm")]
    crate::web::sync_page_theme(p.is_dark);
    Theme::update(cx, |t| {
        t.font_family = app::platform_font_family().into();
        t.font_size = px(13.);
        // macOS 原生液态玻璃与网页真透明演示下，gpui-component 的 RootPlugin 用
        // `t.colors.background` 铺满整窗；必须设为透明才能让底层系统玻璃 /
        // iframe 毛玻璃背板真正透出（各内容区仍各自显式绘制实色底）。
        t.colors.background = if crate::palette::glass_enabled() || cfg!(target_family = "wasm") {
            crate::palette::transparent()
        } else {
            p.canvas
        };
        t.colors.foreground = p.text;
        t.colors.border = p.border;
        t.colors.muted_foreground = p.text_secondary;
        t.colors.input = p.border;
        t.colors.accent = p.hover;
        t.colors.accent_foreground = p.text;
        t.colors.primary = p.accent;
        t.colors.primary_foreground = rgb(0xFFFFFF).into();
        t.colors.selection = crate::palette::alpha_mul(p.accent, 0.24);
        t.colors.sidebar = p.sidebar;
        t.colors.sidebar_foreground = p.text;
        t.colors.sidebar_border = p.divider;
    });
}

/// 当前窗口可持久化的窗口态：只在「可见 + 窗口态」时取。
///
/// Windows 最小化会把 `bounds()` 报成 `-32000`（`WM_MOVE`），但 `is_maximized()`
/// 仍为 false；`window_bounds()` 在 Windows 走 `GetWindowPlacement.rcNormalPosition`，
/// 拿到的始终是还原后的真实位置，不会被最小化污染。
/// 选中项是否「全部已归档」：状态未知（不在已知列表里）时回退到当前视图。
fn selection_all_archived(
    ids: &[ItemId],
    known: &[(ItemId, ItemStatus)],
    fallback_archived: bool,
) -> bool {
    ids.iter().all(|id| {
        known
            .iter()
            .find(|(known_id, _)| known_id == id)
            .map(|(_, status)| *status == ItemStatus::Archived)
            .unwrap_or(fallback_archived)
    })
}

fn saved_window_bounds(window: &Window, cx: &App) -> Option<window_state::SavedBounds> {
    if !window.is_visible() || window.is_maximized() || window.is_fullscreen() {
        return None;
    }
    let WindowBounds::Windowed(bounds) = window.window_bounds() else {
        return None;
    };
    let (ox, oy) = crate::platform::window_geometry::window_display_origin(window, cx);
    let saved = window_state::SavedBounds::new(
        ox + bounds.origin.x.as_f32(),
        oy + bounds.origin.y.as_f32(),
        bounds.size.width.as_f32(),
        bounds.size.height.as_f32(),
    );
    saved.is_valid().then_some(saved)
}

/// 桌面端入口（原生窗口 + 本地图库 + 本地桥 + 自动更新）。
#[cfg(not(target_family = "wasm"))]
pub use app::run::run_desktop;

#[cfg(test)]
#[path = "../tests/unit/lib_selection_tests.rs"]
mod selection_tests;

#[cfg(test)]
#[path = "../tests/unit/lib_nav_legacy_tests.rs"]
mod nav_legacy_tests;

#[cfg(test)]
#[path = "../tests/unit/lib_theme_tests.rs"]
mod theme_tests;

#[cfg(test)]
#[path = "../tests/unit/lib_drag_ghost_tests.rs"]
mod drag_ghost_tests;

#[cfg(test)]
#[path = "../tests/unit/lib_folder_color_tests.rs"]
mod folder_color_tests;

#[cfg(test)]
#[path = "../tests/unit/icon_picker_tests.rs"]
mod icon_picker_tests;

#[cfg(test)]
#[path = "../tests/unit/lib_conditions_tests.rs"]
mod conditions_tests;

#[cfg(test)]
#[path = "../tests/unit/ui_quiet_two_way_gate_tests.rs"]
mod quiet_two_way_gate_tests;

#[cfg(test)]
#[path = "../tests/unit/apple_photos_video_tests.rs"]
mod apple_photos_video_tests;

#[cfg(test)]
#[path = "../tests/unit/flicker_space_switch_tests.rs"]
mod flicker_space_switch_tests;

#[cfg(test)]
#[path = "../tests/unit/disk_space_ui_tests.rs"]
mod disk_space_ui_tests;

#[cfg(test)]
#[path = "../tests/unit/quick_jump_tests.rs"]
mod quick_jump_tests;
#[cfg(test)]
#[path = "../tests/unit/wasm_safety_tests.rs"]
mod wasm_safety_tests;
#[cfg(test)]
#[path = "../tests/unit/waterfall_sidebar_stability_tests.rs"]
mod waterfall_sidebar_stability_tests;

#[cfg(test)]
#[path = "../tests/unit/migration_tests.rs"]
mod migration_tests;
