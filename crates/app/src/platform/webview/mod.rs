//! 阅读区「网页快照」与本地视频播放的原生内嵌 WebView 宿主
//! （Windows WebView2 CompositionController / macOS WKWebView / Linux 空桩）。
//!
//! 分层结构（见 `platform::composition`）：
//! - `protocol.rs`：自定义协议 `fullfold://localhost/<id>/<rel>`、路径穿越防护、MIME、Range；
//! - `state.rs`：滚动可见区 / 探针裁决 / 代际与空闲回收等纯逻辑；
//! - `apply_state.rs`：native surface bounds / 页面几何 / 可见性差分下发；
//! - `windows.rs` / `macos.rs` / `stub.rs`：统一实现 `NativeWebView` 契约的三端后端；
//!   Windows 走 WebView2 CompositionController 挂到 gpui-fast 的 DirectComposition
//!   native surface；macOS 用 wry `build_as_child` 把 WKWebView 挂进 gpui-fast 的
//!   NSView native surface。所有前景 UI 由 GPUI overlay 表面绘制，不再使用
//!   `SetWindowRgn` / CALayer mask 矩形挖洞。

pub(crate) mod annotations_js;
mod annotations_js_script;
mod annotations_margin_js;
pub(crate) mod adopt_js;
mod adopt_js_script;
pub(crate) mod find_js;
mod find_js_script;
mod host_sync;
mod apply_state;
mod webview_applied;
mod links;
pub(crate) mod js_escape;
pub(crate) mod protocol;
pub(crate) mod state;
pub(crate) mod video_player;
mod video_control;
mod video_overlay_page;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
mod windows_input;
#[cfg(target_os = "windows")]
mod windows_support;
// 关键防断编铁律：`stub` 在 macOS/Windows 跑 `cargo test` 时同样强制参与编译与单测。
#[cfg(any(test, not(any(target_os = "macos", target_os = "windows"))))]
mod stub;

#[cfg(target_os = "macos")]
use macos as active;
#[cfg(target_os = "windows")]
use windows as active;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use stub as active;

pub use webview_applied::AppliedState;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use web_time::Instant;

#[allow(unused_imports)]
pub use state::{
    evaluate_inline_video_guard, idle_expired, inline_video_needs_followup_frame,
    inline_video_visible_rect, install_verdict, intersect_logical_rects, native_pointer_decision,
    physical_rect, should_render_reader_hover_tip, video_mount_changed, InlineVideoGuard,
    InstallVerdict, LogicalRect, PointerDecision, PointerKind, ScrollViewportProbe, SyncActions,
    VideoViewportProbe,
};
#[allow(unused_imports)]
pub(crate) use state::IDLE_REAP_AFTER;
#[allow(unused_imports)]
pub use annotations_js::{
    annotations_js, annotations_sync_payload, annotations_sync_payload_for_item,
    annotations_sync_payload_for_view, parse_annotation_message, SnapshotAnnotationMessage,
};
#[allow(unused_imports)]
pub use find_js::{
    find_clear_js, find_js, find_search_js, find_step_js, parse_snapshot_find_message,
    SnapshotFindMessage,
};
#[allow(unused_imports)]
pub use adopt_js::{
    adopt_image_js, adopt_sync_payload, parse_adopt_image_message,
    parse_snapshot_menu_state_message, SnapshotAdoptMessage, SnapshotMenuStateMessage,
};
#[allow(unused_imports)]
pub use protocol::{
    external_link, image_preview_js, is_local_lightbox_src, mime_for_path, navigation_allowed,
    new_window_action, parse_image_preview_message, parse_range, parse_scroll_message,
    parse_video_progress_message, percent_decode, player_html, preview_path_for, resolve_request,
    snapshot_url, split_request, MountedSnapshot, NewWindowAction, SnapshotMount, VideoPage,
    LOCAL_SRC_PREFIXES,
};
#[allow(unused_imports)]
pub(crate) use protocol::{load_url, trace, video_load_url, video_page_for};
#[allow(unused_imports)]
pub use video_player::{
    parse_video_ipc_message, pause_video_js, VideoIpcEvent, VideoPlayerOptions,
};
pub use links::{
    inject_snapshot_bridge_html, parse_open_external_message, resolve_snapshot_url,
    safe_snapshot_external, snapshot_button_action, snapshot_link_action, snapshot_links_js,
    SnapshotOpenAction, SnapshotOpenMessage,
};
#[cfg(not(target_family = "wasm"))]
mod snapshot_temp;
#[cfg(not(target_family = "wasm"))]
#[allow(unused_imports)]
pub(crate) use snapshot_temp::sanitized_snapshot_open_path;

/// 视频页在滚动裁剪下的页面几何：native surface bounds 只覆盖可见矩形，
/// 播放页按完整视频块大小排布并上移 `hidden_top`（逻辑像素），由合成器裁剪。
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)]
pub struct PageGeometry {
    pub full_w: f64,
    pub full_h: f64,
    pub hidden_top: f64,
    pub scale: f32,
}

/// 跨端原生 WebView 后端统一契约（macOS / Windows / stub 全部实现）。
pub(crate) trait NativeWebView {
    /// 设置可见 native surface bounds（逻辑像素 origin/size 与缩放因子）。
    fn set_rect(
        &self,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
    ) -> Result<(), String>;
    /// 下发播放页滚动几何（逻辑像素）；`None` 表示快照页（页面自滚动，无需变换）。
    fn set_page_geometry(&self, geometry: Option<PageGeometry>) -> Result<(), String>;
    fn set_visible(&self, visible: bool) -> Result<(), String>;
    fn focus_parent(&self) -> Result<(), String>;
    fn focus_webview(&self) -> Result<(), String>;
    fn load(&self, url: &str) -> Result<(), String>;
    /// 在页面里执行一段脚本（只用于滚动接力、几何与无害控制命令）。
    fn eval(&self, js: &str) -> Result<(), String>;
    /// 平台合成器显式提交（Windows DirectComposition）；其它平台 no-op。
    fn commit(&self) {}
}

/// 是否支持原生内嵌快照（Linux/Wasm 为 false，阅读区显示兜底入口）。
pub(crate) fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 视频播放是否走内嵌 WebView：Windows WebView2 与 macOS WKWebView 均已打通
/// （本地协议支持 206 Range 流式播放）；Linux 走系统播放器兜底。
pub(crate) fn video_webview_supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 内嵌快照的宿主状态。
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum SnapshotState {
    /// 还没有实例（未创建或已释放）。
    Idle,
    /// 正在后台创建。
    Creating,
    /// 就绪。
    Ready,
    /// 创建失败（多为缺少 WebView2 Runtime / 合成层不可用），阅读区展示温和降级提示。
    Failed(String),
}

/// 每帧从 `AppView` 推给宿主的目标状态。
#[derive(Clone, Debug)]
#[doc(hidden)]
pub struct SnapshotFrame {
    pub mode_snapshot: bool,
    pub video: Option<VideoPage>,
    /// 原生层是否可见（滚动离屏为 false；保留播放器实例与进度）。
    pub visible: bool,
    pub destroy: bool,
    pub item_id: String,
    pub files_root: PathBuf,
    pub source_url: Option<String>,
    /// 独立/外部视频单文件白名单：只允许协议读取该精确文件。
    pub allowed_file: Option<PathBuf>,
    /// 可见 native surface bounds（窗口绝对逻辑坐标）。
    pub origin: (f64, f64),
    pub size: (f64, f64),
    pub scale: f32,
    /// 播放页完整块几何（`None` 表示快照页）。
    pub page: Option<PageGeometry>,
}

impl Default for SnapshotFrame {
    fn default() -> Self {
        Self {
            mode_snapshot: false,
            video: None,
            visible: true,
            destroy: true,
            item_id: String::new(),
            files_root: PathBuf::new(),
            source_url: None,
            allowed_file: None,
            origin: (0.0, 0.0),
            size: (0.0, 0.0),
            scale: 1.0,
            page: None,
        }
    }
}

/// 待创建任务的参数（由 `AppView` 在 `cx.spawn_in` 里使用）。
#[doc(hidden)]
pub struct CreateJob {
    pub generation: u64,
    pub item_id: String,
    pub mount: SnapshotMount,
    pub video_options: Arc<RwLock<VideoPlayerOptions>>,
    pub url: String,
    pub origin: (f64, f64),
    pub size: (f64, f64),
    pub scale: f32,
    /// 加载期主题底色（应用画布色），首个内容帧前避免暗色主题闪白。
    pub bg: (u8, u8, u8),
    pub links: async_channel::Sender<String>,
    pub ipc: async_channel::Sender<String>,
    /// 窗口的 native composition surface（gpui-fast）；由 `AppView` 在窗口初始化时注入。
    #[cfg(not(target_family = "wasm"))]
    pub native_surface: Option<gpui_kit::WindowCompositionSurface>,
    #[cfg(not(target_family = "wasm"))]
    pub native_input: Option<crate::platform::composition::NativeInputRouter>,
}

/// 阅读区快照宿主：管挂载点、可见性、位置与空闲回收。
#[doc(hidden)]
pub struct SnapshotHost {
    mount: SnapshotMount,
    video_options: Arc<RwLock<VideoPlayerOptions>>,
    links_tx: async_channel::Sender<String>,
    links_rx: async_channel::Receiver<String>,
    ipc_tx: async_channel::Sender<String>,
    ipc_rx: async_channel::Receiver<String>,
    viewport: Rc<Cell<(f32, f32, f32, f32, f32)>>,
    live: Option<Box<dyn NativeWebView>>,
    state: SnapshotState,
    mounted_item: Option<String>,
    mounted_source_url: Option<String>,
    mounted_video: Option<VideoPage>,
    applied: AppliedState,
    create_gen: u64,
    video_generation: u64,
    /// 已收到当前代次 `video-ready` 的页面代次；换页/重载/挂起立即失效。
    video_script_ready_generation: Option<u64>,
    /// 页内标注浮层最近一次下发的开合态与载荷签名（换页/重载/Ready 立即失效）。
    video_overlay_open: Option<bool>,
    video_overlay_sig: Option<String>,
    /// 加载期主题底色（应用画布色）。
    backdrop: (u8, u8, u8),
    idle_since: Option<Instant>,
    sheltered: bool,
    reap_wakeup_due: bool,
    annotation_sig: Option<String>,
    adopt_sig: Option<String>,
    find_sig: Option<String>,
    #[cfg(not(target_family = "wasm"))]
    native_surface: Option<gpui_kit::WindowCompositionSurface>,
    #[cfg(not(target_family = "wasm"))]
    native_input: Option<crate::platform::composition::NativeInputRouter>,
}

impl Default for SnapshotHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapshotHost {
    #[doc(hidden)]
    pub fn new() -> Self {
        #[cfg(not(target_family = "wasm"))]
        snapshot_temp::cleanup_stale_snapshot_open_copies();
        let (links_tx, links_rx) = async_channel::unbounded();
        let (ipc_tx, ipc_rx) = async_channel::unbounded();
        Self {
            mount: Arc::new(RwLock::new(None)),
            video_options: Arc::new(RwLock::new(VideoPlayerOptions::default())),
            links_tx,
            links_rx,
            ipc_tx,
            ipc_rx,
            viewport: Rc::new(Cell::new((0.0, 0.0, 0.0, 0.0, 0.0))),
            live: None,
            state: SnapshotState::Idle,
            mounted_item: None,
            mounted_source_url: None,
            mounted_video: None,
            applied: AppliedState::default(),
            create_gen: 0,
            video_generation: 0,
            video_script_ready_generation: None,
            video_overlay_open: None,
            video_overlay_sig: None,
            backdrop: (255, 255, 255),
            idle_since: None,
            sheltered: false,
            reap_wakeup_due: false,
            annotation_sig: None,
            adopt_sig: None,
            find_sig: None,
            #[cfg(not(target_family = "wasm"))]
            native_surface: None,
            #[cfg(not(target_family = "wasm"))]
            native_input: None,
        }
    }

    /// 绑定窗口的 native composition surface（由 `AppView` 在窗口创建时注入）。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn set_composition(
        &mut self,
        surface: gpui_kit::WindowCompositionSurface,
        native_input: crate::platform::composition::NativeInputRouter,
    ) {
        self.native_surface = Some(surface);
        self.native_input = Some(native_input);
    }

    pub(crate) fn viewport_sink(&self) -> Rc<Cell<(f32, f32, f32, f32, f32)>> {
        self.viewport.clone()
    }

    #[doc(hidden)]
    pub fn state(&self) -> SnapshotState {
        self.state.clone()
    }

    pub(crate) fn external_links(&self) -> async_channel::Receiver<String> {
        self.links_rx.clone()
    }

    pub(crate) fn image_previews(&self) -> async_channel::Receiver<String> {
        self.ipc_rx.clone()
    }

    #[doc(hidden)]
    pub fn sync(&mut self, frame: &SnapshotFrame) -> SyncActions {
        let mut actions = SyncActions::default();

        if frame.destroy {
            self.destroy();
            return actions;
        }

        let video_mode = frame.video.is_some();
        if !frame.mode_snapshot && !video_mode {
            if !self.sheltered {
                trace("suspend (mode=clean)");
                if let Some(live) = &self.live {
                    if self.mounted_video.is_some() {
                        let _ = live.eval(pause_video_js());
                    }
                    let _ = live.set_visible(false);
                    let _ = live.focus_parent();
                    let _ = live.load("about:blank");
                    self.idle_since = Some(Instant::now());
                    self.reap_wakeup_due = true;
                }
                self.create_gen += 1;
                self.video_script_ready_generation = None;
                self.reset_video_overlay_state();
                if matches!(self.state, SnapshotState::Creating) {
                    self.state = SnapshotState::Idle;
                }
                self.applied.reset();
                self.sheltered = true;
            }
            return actions;
        }

        self.idle_since = None;

        let item_changed = video_mount_changed(
            self.mounted_item.as_deref(),
            self.mounted_video.as_ref(),
            self.mounted_source_url.as_deref(),
            &frame.item_id,
            frame.video.as_ref(),
            frame.source_url.as_deref(),
        );
        let reload_needed = item_changed || self.sheltered;
        if item_changed {
            self.adopt_sig = None;
            self.find_sig = None;
            self.video_script_ready_generation = None;
            self.reset_video_overlay_state();
            self.create_gen += 1;
            if matches!(self.state, SnapshotState::Creating | SnapshotState::Failed(_)) {
                self.state = SnapshotState::Idle;
            }
        }
        if video_mode && reload_needed {
            self.video_generation += 1;
            self.video_script_ready_generation = None;
            self.reset_video_overlay_state();
        }
        let mount = MountedSnapshot {
            item_id: frame.item_id.clone(),
            files_root: frame.files_root.clone(),
            source_url: frame.source_url.clone(),
            video: frame.video.clone(),
            video_generation: self.video_generation,
            allowed_file: frame.allowed_file.clone(),
        };
        let url = match frame.video.as_ref() {
            Some(video) => video_load_url(&frame.item_id, &video.video_id, self.video_generation),
            None => load_url(&frame.item_id),
        };
        if let Ok(mut guard) = self.mount.write() {
            if guard.as_ref() != Some(&mount) {
                *guard = Some(mount);
            }
        }
        self.mounted_item = Some(frame.item_id.clone());
        self.mounted_source_url = frame.source_url.clone();
        self.mounted_video = frame.video.clone();

        let rect = (
            frame.origin.0,
            frame.origin.1,
            frame.size.0.max(0.0),
            frame.size.1.max(0.0),
        );
        let scale = frame.scale;

        if self.live.is_none() {
            if matches!(self.state, SnapshotState::Creating | SnapshotState::Failed(_)) {
                return actions;
            }
            if rect.2 < 2.0 || rect.3 < 2.0 {
                return actions;
            }
            self.create_gen += 1;
            self.video_script_ready_generation = None;
            self.state = SnapshotState::Creating;
            self.applied.reset();
            self.sheltered = false;
            actions.create = Some(CreateJob {
                generation: self.create_gen,
                item_id: frame.item_id.clone(),
                mount: self.mount.clone(),
                video_options: self.video_options.clone(),
                url,
                origin: (rect.0, rect.1),
                size: (rect.2, rect.3),
                scale,
                bg: self.backdrop,
                links: self.links_tx.clone(),
                ipc: self.ipc_tx.clone(),
                #[cfg(not(target_family = "wasm"))]
                native_surface: self.native_surface.clone(),
                #[cfg(not(target_family = "wasm"))]
                native_input: self.native_input.clone(),
            });
            return actions;
        }

        if let Some(live) = &self.live {
            if reload_needed {
                trace(format!(
                    "load {url} item_changed={item_changed} sheltered={}",
                    self.sheltered
                ));
                self.video_script_ready_generation = None;
                if self.mounted_video.is_some() {
                    let _ = live.eval(pause_video_js());
                }
                let _ = live.load(&url);
                self.applied.reset();
            }
            self.sheltered = false;

            let physical = physical_rect(rect, scale);
            let safe_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
            apply_state::apply_layer_state(
                live.as_ref(),
                &mut self.applied,
                frame,
                physical,
                safe_scale,
            );
        }
        actions
    }

    /// 把系统键盘焦点归还主窗口（GPUI 查找条/弹层接管输入前调用）。
    pub(crate) fn focus_parent(&self) {
        if let Some(live) = &self.live {
            let _ = live.focus_parent();
        }
    }

    #[doc(hidden)]
    pub fn create_is_current(&self, generation: u64, item_id: &str) -> bool {
        generation == self.create_gen
            && self.state == SnapshotState::Creating
            && self.mounted_item.as_deref() == Some(item_id)
            && !self.sheltered
            && self.live.is_none()
    }

    pub(crate) fn has_video(&self, item_id: &str, video_id: &str) -> bool {
        !self.sheltered && self.mounted_item.as_deref() == Some(item_id)
            && self.mounted_video.as_ref().is_some_and(|video| video.video_id == video_id)
    }

    /// 只接收当前条目、视频和页面代次发出的消息。
    #[doc(hidden)]
    pub fn current_video_event(
        &mut self,
        message: &str,
        item_id: &str,
        video_id: &str,
    ) -> Option<VideoIpcEvent> {
        if !self.has_video(item_id, video_id) {
            return None;
        }
        let event = video_player::parse_mounted_video_event(
            message,
            video_id,
            self.video_generation,
        )?;
        if matches!(event, VideoIpcEvent::Ready { .. }) {
            // 页面脚本可能比 install 回调更早到：Creating 时也记录当前代次就绪，
            // install 时不再清掉，避免首帧加载窗口出现“脚本永不就绪”的假阴性。
            match self.state {
                SnapshotState::Creating => {}
                SnapshotState::Ready if self.video_command_live() => {}
                _ => return None,
            }
            self.video_script_ready_generation = Some(self.video_generation);
            self.reset_video_overlay_state();
            // 页面就绪后重新下发几何/可见性，确保滚动裁剪后的页面几何已生效。
            self.applied.reset();
        }
        Some(event)
    }

    /// 设置加载期主题底色（应用画布色）。
    pub fn set_backdrop_color(&mut self, bg: (u8, u8, u8)) {
        self.backdrop = bg;
    }

    pub(crate) fn reset_video_overlay_state(&mut self) {
        self.video_overlay_open = None;
        self.video_overlay_sig = None;
    }

    pub(crate) fn install<L: NativeWebView + 'static>(
        &mut self,
        generation: u64,
        live: L,
        item_id: &str,
    ) {
        trace(format!(
            "install generation={generation} current={} id={item_id}",
            self.create_gen
        ));
        match install_verdict(
            generation,
            self.create_gen,
            self.mounted_item.as_deref(),
            item_id,
        ) {
            InstallVerdict::Stale => {
                drop(live);
                return;
            }
            InstallVerdict::Abandoned => {
                drop(live);
                self.state = SnapshotState::Idle;
                return;
            }
            InstallVerdict::Accept => {}
        }
        self.live = Some(Box::new(live));
        self.state = SnapshotState::Ready;
        self.applied.reset();
        self.sheltered = false;
        self.annotation_sig = None;
        self.adopt_sig = None;
    }

    #[doc(hidden)]
    pub fn fail(&mut self, generation: u64, message: String) {
        if generation != self.create_gen {
            return;
        }
        self.state = SnapshotState::Failed(message);
    }

    pub(crate) fn maybe_reap_idle(&mut self, now: Instant) {
        if let Some(since) = self.idle_since {
            if idle_expired(since, now) {
                self.destroy();
            }
        }
    }

    pub(crate) fn take_reap_wakeup(&mut self) -> bool {
        std::mem::take(&mut self.reap_wakeup_due)
    }

    #[doc(hidden)]
    pub fn destroy(&mut self) {
        if let Some(live) = &self.live {
            if self.mounted_video.is_some() {
                let _ = live.eval(pause_video_js());
            }
            let _ = live.focus_parent();
        }
        if let Some(live) = self.live.take() {
            drop(live);
        }
        if let Ok(mut guard) = self.mount.write() {
            *guard = None;
        }
        self.create_gen += 1;
        self.state = SnapshotState::Idle;
        self.video_script_ready_generation = None;
        self.reset_video_overlay_state();
        self.mounted_item = None;
        self.mounted_source_url = None;
        self.mounted_video = None;
        self.applied.reset();
        self.viewport.set((0.0, 0.0, 0.0, 0.0, 0.0));
        self.idle_since = None;
        self.sheltered = false;
        self.annotation_sig = None;
        self.adopt_sig = None;
    }

    #[doc(hidden)]
    pub fn mounted_item(&self) -> Option<&str> {
        self.mounted_item.as_deref()
    }

    #[doc(hidden)]
    pub fn applied_mut(&mut self) -> &mut AppliedState {
        &mut self.applied
    }
}

/// 原生 WebView 加载期/空文档底色：播放内嵌视频页时用恒定暗色舞台底（防白块），
/// 其余页面跟随应用画布（暗色主题不闪白）。返回 RGB 字节，供 `set_backdrop_color`。
#[doc(hidden)]
pub fn webview_backdrop_rgb(video_page: bool, canvas: gpui_kit::Hsla) -> (u8, u8, u8) {
    let color = if video_page {
        crate::palette::inline_video_stage()
    } else {
        canvas
    };
    let rgb = color.to_rgb();
    (
        (rgb.r * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgb.g * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgb.b * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// 供 `AppView` 创建任务使用：把 `CreateJob` 变成真实实例。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn create(
    raw: raw_window_handle::RawWindowHandle,
    job: &CreateJob,
) -> Result<active::Live, String> {
    active::create(
        raw,
        job.native_surface.clone(),
        job.native_input.clone(),
        job.mount.clone(),
        job.video_options.clone(),
        &job.url,
        job.origin,
        job.size,
        job.scale,
        job.bg,
        job.links.clone(),
        job.ipc.clone(),
    )
}

/// 取当前存活窗口的原生句柄。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn current_raw(
    window: &gpui_kit::Window,
) -> Option<raw_window_handle::RawWindowHandle> {
    use raw_window_handle::HasWindowHandle;
    HasWindowHandle::window_handle(window)
        .ok()
        .map(|handle| handle.as_raw())
}

/// 没有原生 WebView 的平台无需窗口句柄，由 create 返回降级原因。
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn current_raw(_window: &gpui_kit::Window) -> Option<()> {
    Some(())
}

/// Linux / Wasm 等平台：没有可用的原生 WebView，直接给出可读的降级原因。
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn create(_raw: (), job: &CreateJob) -> Result<active::Live, String> {
    stub::create_stub(job)
}

#[cfg(test)]
mod tests;
