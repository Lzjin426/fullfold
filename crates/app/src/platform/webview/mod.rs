//! 阅读区「网页快照」与本地视频播放的原生内嵌 WebView 宿主（Windows WebView2 / macOS WKWebView / Linux 空桩）。
//!
//! 分层结构：
//! - `protocol.rs`：自定义协议 `fullfold://localhost/<id>/<rel>`、路径穿越防护、MIME、Range、播放页与 wry 应答；
//! - `freeze.rs`：遮挡矩阵、冻结帧状态机、代际裁决与原生属性差分计划；
//! - `macos.rs` / `windows.rs` / `stub.rs`：统一实现 `NativeWebView` 契约的三端后端；
//!   `stub.rs` 在测试模式下强制参与编译并由单测覆盖，杜绝 Linux/Wasm 契约漂移断编。

pub(crate) mod annotations_js;
mod annotations_js_script;
mod annotations_margin_js;
pub(crate) mod adopt_js;
mod clip;
mod adopt_js_script;
pub(crate) mod find_js;
mod find_js_script;
mod host_sync;
pub(crate) mod freeze;
mod links;
pub(crate) mod protocol;
pub(crate) mod video_player;
mod video_control;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
// 关键防断编铁律：`stub` 在 macOS/Windows 跑 `cargo test` 时同样强制参与编译与单测。
#[cfg(any(test, not(any(target_os = "macos", target_os = "windows"))))]
mod stub;

#[cfg(target_os = "macos")]
use macos as active;
#[cfg(target_os = "windows")]
use windows as active;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use stub as active;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use web_time::Instant;

#[allow(unused_imports)]
pub use clip::{hit_region_contains, local_hit_rects, merge_clip_rects};
pub use freeze::{
    evaluate_inline_video_guard, idle_expired, inline_video_clip_rect,
    inline_video_needs_followup_frame, install_verdict, intersect_logical_rects,
    should_render_reader_hover_tip, should_show_webview, subtract_logical_rects, video_load_gate,
    video_mount_changed, AppliedState, FreezeController, FreezeJob, FreezeOutcome, FreezeStep,
    FrozenBackdrop, InlineVideoGuard, InstallVerdict, LogicalRect, OcclusionInput,
    ScrollViewportProbe, SyncActions, VideoLoadGate, VideoViewportProbe,
};
#[allow(unused_imports)]
pub(crate) use freeze::{FREEZE_CAPTURE_TIMEOUT, IDLE_REAP_AFTER};
#[allow(unused_imports)]
pub use annotations_js::{
    annotations_js, annotations_sync_payload, annotations_sync_payload_for_view,
    parse_annotation_message, SnapshotAnnotationMessage,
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

use freeze::{local_clip_rects, physical_rect};

/// 跨端原生 WebView 后端统一契约（macOS / Windows / stub 全部实现）。
pub(crate) trait NativeWebView {
    fn set_rect(
        &self,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
    ) -> Result<(), String>;
    /// 原生裁剪区域（物理像素，相对 WebView 左上角）；`None`=清除，`Some(&[])`=隐藏。
    fn set_clip_rects(&self, rects: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String>;
    fn set_visible(&self, visible: bool) -> Result<(), String>;
    fn focus_parent(&self) -> Result<(), String>;
    fn focus_webview(&self) -> Result<(), String>;
    fn load(&self, url: &str) -> Result<(), String>;
    /// 在页面里执行一段脚本（只用于滚动接力等无害操作）。
    fn eval(&self, js: &str) -> Result<(), String>;
    fn capture_snapshot(
        &self,
    ) -> Option<(
        async_channel::Sender<FreezeOutcome>,
        async_channel::Receiver<FreezeOutcome>,
    )>;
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
    /// 正在后台创建（Windows 上 `build_as_child` 可能耗时数十毫秒）。
    Creating,
    /// 就绪。
    Ready,
    /// 创建失败（多为缺少 WebView2 Runtime），阅读区展示温和降级提示。
    Failed(String),
}

/// 每帧从 `AppView` 推给宿主的目标状态。
#[derive(Clone, Debug)]
#[doc(hidden)]
pub struct SnapshotFrame {
    pub mode_snapshot: bool,
    pub video: Option<VideoPage>,
    pub occluded: bool,
    pub destroy: bool,
    pub item_id: String,
    pub files_root: PathBuf,
    pub source_url: Option<String>,
    /// 独立/外部视频单文件白名单：只允许协议读取该精确文件。
    pub allowed_file: Option<PathBuf>,
    pub origin: (f64, f64),
    pub size: (f64, f64),
    pub scale: f32,
    /// `None` = 原生完整显示；`Some(rects)` = 仅保留这些绝对逻辑矩形（空 = 隐藏）。
    pub clip_rects: Option<Vec<(f64, f64, f64, f64)>>,
    pub release_focus: bool,
}

impl Default for SnapshotFrame {
    fn default() -> Self {
        Self {
            mode_snapshot: false,
            video: None,
            occluded: false,
            destroy: true,
            item_id: String::new(),
            files_root: PathBuf::new(),
            source_url: None,
            allowed_file: None,
            origin: (0.0, 0.0),
            size: (0.0, 0.0),
            scale: 1.0,
            clip_rects: None,
            release_focus: false,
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
}

/// 阅读区快照宿主：管挂载点、可见性、位置、冻结帧与空闲回收。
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
    freeze: FreezeController,
    create_gen: u64,
    video_generation: u64,
    /// 已收到当前代次 `video-ready` 的页面代次；换页/重载/挂起立即失效。
    video_script_ready_generation: Option<u64>,
    /// 加载期主题底色（应用画布色）。
    backdrop: (u8, u8, u8),
    idle_since: Option<Instant>,
    sheltered: bool,
    focus_return_pending: bool,
    reap_wakeup_due: bool,
    annotation_sig: Option<String>,
    adopt_sig: Option<String>,
    find_sig: Option<String>,
}

impl Default for SnapshotHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapshotHost {
    #[doc(hidden)]
    pub fn new() -> Self {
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
            freeze: FreezeController::default(),
            create_gen: 0,
            video_generation: 0,
            video_script_ready_generation: None,
            backdrop: (255, 255, 255),
            idle_since: None,
            sheltered: false,
            focus_return_pending: false,
            reap_wakeup_due: false,
            annotation_sig: None,
            adopt_sig: None,
            find_sig: None,
        }
    }

    pub(crate) fn viewport_sink(&self) -> Rc<Cell<(f32, f32, f32, f32, f32)>> {
        self.viewport.clone()
    }

    #[doc(hidden)]
    pub fn state(&self) -> SnapshotState {
        self.state.clone()
    }

    pub(crate) fn frozen_backdrop(&self) -> FrozenBackdrop {
        self.freeze.backdrop()
    }

    pub(crate) fn finish_freeze(
        &mut self,
        generation: u64,
        item_id: &str,
        outcome: FreezeOutcome,
    ) -> bool {
        self.freeze.finish(generation, item_id, outcome)
    }

    pub(crate) fn flush_retired_images(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) {
        for image in self.freeze.drain_retired() {
            cx.drop_image(image, Some(window));
        }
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
            self.freeze.clear();
            if !self.sheltered {
                trace("suspend (mode=clean)");
                if let Some(live) = &self.live {
                    if self.mounted_video.is_some() {
                        let _ = live.eval(pause_video_js());
                    }
                    let _ = live.set_visible(false);
                    let _ = live.load("about:blank");
                    self.idle_since = Some(Instant::now());
                    self.reap_wakeup_due = true;
                }
                self.create_gen += 1;
                self.video_script_ready_generation = None;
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
        match video_load_gate(
            frame.video.is_some(),
            frame.occluded,
            self.live.is_some(),
            reload_needed,
        ) {
            VideoLoadGate::DeferCreate => {
                // 遮挡态下首次挂载或创建在飞：跳过创建/加载并作废在飞任务，
                // 等解除遮挡的那一帧再创建，避免 autoplay 新页抢跑出声。
                self.freeze.clear();
                if matches!(self.state, SnapshotState::Creating) {
                    self.create_gen += 1;
                    self.state = SnapshotState::Idle;
                    self.sheltered = true;
                }
                return actions;
            }
            VideoLoadGate::DeferReload => {
                // 遮挡态下切换视频/从挂起恢复：先暂停销毁旧 live，不加载 autoplay 新页，
                // 等解除遮挡后按最新 VideoPage 重建。
                self.destroy();
                return actions;
            }
            VideoLoadGate::Allow => {}
        }
        if item_changed {
            self.freeze.clear();
            self.adopt_sig = None;
            self.find_sig = None;
            self.video_script_ready_generation = None;
            self.create_gen += 1;
            if matches!(self.state, SnapshotState::Creating) {
                self.state = SnapshotState::Idle;
            }
        }
        if video_mode && reload_needed {
            self.video_generation += 1;
            self.video_script_ready_generation = None;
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
            let needs_write = guard.as_ref() != Some(&mount);
            if needs_write {
                *guard = Some(mount.clone());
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
            self.freeze.clear();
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
            });
            return actions;
        }

        if let Some(live) = &self.live {
            let reload = reload_needed;
            if reload {
                trace(format!(
                    "load {url} item_changed={item_changed} sheltered={}",
                    self.sheltered
                ));
                self.video_script_ready_generation = None;
                if self.mounted_video.is_some() {
                    let _ = live.eval(pause_video_js());
                }
                let _ = live.load(&url);
                self.freeze.clear();
            }
            self.sheltered = false;

            let can_capture_live = !reload
                && self.applied.visible() == Some(true)
                && active::capture_freeze_supported();
            let step = self.freeze.step(
                frame.occluded,
                can_capture_live,
                &frame.item_id,
                (rect.2 as f32, rect.3 as f32),
            );
            let mut effective_visible = step.effective_visible;
            actions.request_next_frame = step.request_next_frame;
            if step.pause_video && frame.video.is_some() {
                // 遮挡浮层出现的首帧立刻暂停视频，隐藏原生窗口后绝不允许声音继续泄漏。
                let _ = live.eval(pause_video_js());
            }

            if let Some(generation) = step.start_capture {
                if let Some((timeout_tx, rx)) = live.capture_snapshot() {
                    trace(format!("freeze capture start gen={generation}"));
                    actions.freeze = Some(FreezeJob {
                        generation,
                        item_id: frame.item_id.clone(),
                        timeout_tx,
                        rx,
                    });
                } else {
                    self.freeze.abort_capture_to_fallback(generation);
                    effective_visible = false;
                }
            }

            let physical = physical_rect(rect, scale);
            let (set_rect, set_visible) = self.applied.plan(physical, effective_visible);
            let safe_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
            if set_rect {
                let s = safe_scale as f64;
                let rect = (
                    physical.0 as f64 / s,
                    physical.1 as f64 / s,
                    physical.2 as f64 / s,
                    physical.3 as f64 / s,
                );
                let _ = live.set_rect((rect.0, rect.1), (rect.2, rect.3), safe_scale);
            }
            let target_clip = frame.clip_rects.as_deref()
                .and_then(|rects| local_clip_rects(physical, rects, safe_scale));
            if self.applied.plan_clip(target_clip.clone()) {
                let _ = live.set_clip_rects(target_clip.as_deref());
            }
            if set_visible {
                trace(format!(
                    "set_visible({effective_visible}) occluded={}",
                    frame.occluded
                ));
                let _ = live.set_visible(effective_visible);
                if !effective_visible && frame.release_focus {
                    let _ = live.focus_parent();
                    self.focus_return_pending = true;
                } else if effective_visible && self.focus_return_pending {
                    self.focus_return_pending = false;
                    let _ = live.focus_webview();
                }
            }
        }
        actions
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
        }
        Some(event)
    }

    /// 设置加载期主题底色（应用画布色）：只影响空文档期的原生/页面底色，
    /// 存档页内容渲染后即还原页面自身配色，不改变快照保真度。
    pub fn set_backdrop_color(&mut self, bg: (u8, u8, u8)) {
        self.backdrop = bg;
    }

    /// 注入最新视频播放页参数（记忆音量、静音与倍速）。
    pub(crate) fn set_video_options(&mut self, opts: VideoPlayerOptions) {
        if let Ok(mut guard) = self.video_options.write() {
            *guard = opts;
        }
    }

    /// 关闭快照页内一次性配图菜单（GPUI 侧收到 Esc 时兜底，不触碰遮挡矩阵）。
    pub(crate) fn close_snapshot_menu(&self) {
        let Some(live) = &self.live else {
            return;
        };
        let _ = live.eval("if(window.__ffAdopt&&window.__ffAdopt.close){window.__ffAdopt.close();}");
    }

    /// 把快照页滚到相对位置（0..1）；尚未创建/已释放时静默忽略。
    /// 脚本只拼接了格式化后的浮点数，不含任何外部输入。
    pub fn scroll_to_fraction(&self, fraction: f32) {
        let Some(live) = &self.live else {
            return;
        };
        let f = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let js = format!(
            "(() => {{
  const doc = document.documentElement;
  const max = doc ? doc.scrollHeight - window.innerHeight : 0;
  window.scrollTo(0, {f:.4} * Math.max(0, max));
}})();"
        );
        let _ = live.eval(&js);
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
        self.mounted_item = None;
        self.mounted_source_url = None;
        self.mounted_video = None;
        self.applied.reset();
        self.freeze.clear();
        self.viewport.set((0.0, 0.0, 0.0, 0.0, 0.0));
        self.idle_since = None;
        self.sheltered = false;
        self.annotation_sig = None;
        self.adopt_sig = None;
        self.focus_return_pending = false;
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

/// 供 `AppView` 创建任务使用：把 `CreateJob` 变成真实实例。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn create(
    raw: raw_window_handle::RawWindowHandle,
    job: &CreateJob,
) -> Result<active::Live, String> {
    active::create(
        raw,
        job.mount.clone(),
        job.video_options.clone(),
        &job.url,
        job.origin,
        job.size,
        job.scale,
        false,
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

/// 不支持内嵌快照的平台：没有原生句柄，创建必然走降级。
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
mod tests {
    use super::{stub, CreateJob, NativeWebView};
    use std::sync::{Arc, RwLock};

    #[test]
    fn stub_backend_satisfies_native_webview_contract() {
        let live: &dyn NativeWebView = &stub::Live;
        assert!(live.set_rect((0.0, 0.0), (800.0, 600.0), 2.0).is_ok());
        assert!(live.set_clip_rects(None).is_ok());
        assert!(live.set_clip_rects(Some(&[(0, 0, 10, 10)])).is_ok());
        assert!(live.set_visible(true).is_ok());
        assert!(live.set_visible(false).is_ok());
        assert!(live.focus_parent().is_ok());
        assert!(live.focus_webview().is_ok());
        assert!(live.load("about:blank").is_ok());
        assert!(live.capture_snapshot().is_none());
        assert!(!stub::capture_freeze_supported());

        let (links, _) = async_channel::unbounded();
        let (ipc, _) = async_channel::unbounded();
        let job = CreateJob {
            generation: 1,
            item_id: "item-1".to_string(),
            mount: Arc::new(RwLock::new(None)),
            video_options: Arc::new(RwLock::new(super::VideoPlayerOptions::default())),
            url: "fullfold://localhost/item-1/snapshot.html".to_string(),
            origin: (0.0, 0.0),
            size: (640.0, 480.0),
            scale: 1.0,
            bg: (255, 255, 255),
            links,
            ipc,
        };
        assert!(stub::create_stub(&job).is_err());
    }

}
