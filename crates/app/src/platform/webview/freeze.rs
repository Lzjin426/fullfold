//! 遮挡矩阵、冻结帧状态机、代际裁决与原生属性差分计划（纯平台无关逻辑）。

use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use super::protocol::{trace, VideoPage};
use super::CreateJob;

/// 切回「纯净阅读」后，空闲多久彻底释放 WebView 子进程。
pub(crate) const IDLE_REAP_AFTER: Duration = Duration::from_secs(30);

/// 遮挡前异步抓取 WKWebView 冻结帧的超时兜底：超时后必须立刻隐藏 WebView，
/// 绝不能让 GPUI 弹窗或菜单永久被原生子窗口挡住。
pub(crate) const FREEZE_CAPTURE_TIMEOUT: Duration = Duration::from_millis(120);

/// 遮挡矩阵：只有全部「无遮挡」条件成立，才允许显示内嵌 WebView。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct OcclusionInput {
    pub space_clips: bool,
    pub mode_snapshot: bool,
    /// 阅读区当前是视频播放模式（已下载的可播放视频条目）。
    pub mode_video: bool,
    pub loading: bool,
    pub has_error: bool,
    pub has_snapshot: bool,
    pub is_article: bool,
    /// 当前阅读条目是视频。
    pub is_video: bool,
    pub welcome: bool,
    pub settings: bool,
    pub quiet_dialog: bool,
    pub dialog: bool,
    pub overlay: bool,
    pub reader: bool,
    pub drag: bool,
    pub context_menu: bool,
    pub popup: bool,
    pub typography: bool,
    pub bottom_folder: bool,
    pub notices: bool,
    /// 右上角剪贴板图片浮条（独立于通知卡，必须纳入同一遮挡矩阵）。
    pub clipboard_prompt: bool,
    /// 扩展配对确认弹层 / 图片采纳选择表 / 重抓确认等应用级浮层。
    pub pair_prompt: bool,
    pub inspector_popover: bool,
    pub image_pick: bool,
    pub recapture_dialog: bool,
    pub quiet_repo_picker: bool,
    pub obsidian_picker: bool,
    pub hover_tip: bool,
    /// 划词浮层（高亮/批注气泡）可见时必须隐藏，否则会被原生子窗口盖住。
    pub selection_popover: bool,
    /// 快照正文图片灯箱（点图打开的 GPUI 浮层）。
    pub image_preview: bool,
    /// Ctrl+K 全局搜索面板：原生 WebView 必须隐藏，否则会盖住搜索结果。
    pub search_panel: bool,
    /// 阅读器「归档」二次确认气泡。
    pub archive_confirm: bool,
    /// Quiet 版本历史弹窗。
    pub quiet_versions: bool,
    /// 阅读器页内查找悬浮条（纯净阅读 ⌘/Ctrl+F）。
    pub find_bar: bool,
    /// 阅读器左缘目录展开卡片。
    pub toc_open: bool,
    /// 阅读器批注抽屉处于悬浮覆盖模式。
    pub anno_overlay: bool,
}

/// 纯函数版本的「是否显示内嵌快照」：任一遮挡成立立即 false。
#[doc(hidden)]
pub fn should_show_webview(input: &OcclusionInput) -> bool {
    if !input.space_clips || input.loading || input.has_error {
        return false;
    }
    let content_ok = if input.mode_video {
        input.is_video
    } else {
        input.mode_snapshot && input.has_snapshot && input.is_article
    };
    if !content_ok {
        return false;
    }
    !(input.welcome
        || input.settings
        || input.quiet_dialog
        || input.dialog
        || input.overlay
        || input.reader
        || input.drag
        || input.context_menu
        || input.popup
        || input.typography
        || input.bottom_folder
        || input.notices
        || input.clipboard_prompt || input.pair_prompt || input.inspector_popover
        || input.image_pick || input.recapture_dialog || input.quiet_repo_picker
        || input.obsidian_picker || input.hover_tip
        || input.selection_popover
        || input.image_preview
        || input.search_panel
        || input.archive_confirm
        || input.quiet_versions
        || input.find_bar
        || input.toc_open
        || input.anno_overlay)
}

/// 活跃原位视频块的每帧几何探针（带渲染帧号 `paint_gen`）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct VideoViewportProbe {
    pub origin: (f32, f32),
    pub size: (f32, f32),
    pub scale: f32,
    pub paint_gen: u64,
}

/// 阅读正文滚动容器的每帧几何探针（带渲染帧号 `paint_gen`）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct ScrollViewportProbe {
    pub origin: (f32, f32),
    pub size: (f32, f32),
    pub scale: f32,
    pub paint_gen: u64,
}

/// 逻辑像素矩形（窗口绝对坐标）。
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LogicalRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn is_valid(self) -> bool {
        self.w > 0.5 && self.h > 0.5 && self.x.is_finite() && self.y.is_finite()
    }
}

/// 两个矩形交集；无正面积交集返回 `None`。
#[doc(hidden)]
pub fn intersect_logical_rects(a: LogicalRect, b: LogicalRect) -> Option<LogicalRect> {
    if !a.is_valid() || !b.is_valid() {
        return None;
    }
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    (right - left > 0.01 && bottom - top > 0.01).then(|| {
        LogicalRect::new(left, top, right - left, bottom - top)
    })
}

/// 从 `keep` 中扣除若干遮挡矩形，返回互不重叠的剩余矩形（最多 1 + 4×excludes）。
#[doc(hidden)]
pub fn subtract_logical_rects(keep: LogicalRect, excludes: &[LogicalRect]) -> Vec<LogicalRect> {
    let mut pieces = vec![keep];
    for exclude in excludes.iter().copied().filter(|r| r.is_valid()) {
        let mut next = Vec::new();
        for piece in pieces {
            let Some(cut) = intersect_logical_rects(piece, exclude) else {
                next.push(piece);
                continue;
            };
            let piece_right = piece.x + piece.w;
            let piece_bottom = piece.y + piece.h;
            let cut_right = cut.x + cut.w;
            let cut_bottom = cut.y + cut.h;
            if cut.y - piece.y > 0.01 {
                next.push(LogicalRect::new(
                    piece.x,
                    piece.y,
                    piece.w,
                    cut.y - piece.y,
                ));
            }
            if piece_bottom - cut_bottom > 0.01 {
                next.push(LogicalRect::new(
                    piece.x,
                    cut_bottom,
                    piece.w,
                    piece_bottom - cut_bottom,
                ));
            }
            if cut.x - piece.x > 0.01 {
                next.push(LogicalRect::new(
                    piece.x,
                    cut.y,
                    cut.x - piece.x,
                    cut.h,
                ));
            }
            if piece_right - cut_right > 0.01 {
                next.push(LogicalRect::new(
                    cut_right,
                    cut.y,
                    piece_right - cut_right,
                    cut.h,
                ));
            }
        }
        pieces = next;
        if pieces.is_empty() {
            break;
        }
    }
    pieces
}

/// 原位视频块的视口裁决：保留播放状态，只在需要时裁剪 / 隐藏原生层。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum InlineVideoGuard {
    /// 刚刚激活，等待首帧 canvas 探针上报真实位置。
    WaitingFirstPaint,
    /// 视频块与滚动视口有正面积交集：允许显示（部分露出由原生裁剪收敛）。
    Visible,
    /// 未绘制（已滚出虚拟列表）或完全离开滚动视口：隐藏原生层但保留播放器实例与进度。
    Offscreen,
}

/// 原位视频块与阅读滚动视口的交集矩形（绝对逻辑坐标）。
#[doc(hidden)]
pub fn inline_video_clip_rect(
    video: VideoViewportProbe,
    scroll: ScrollViewportProbe,
) -> Option<LogicalRect> {
    if video.size.0 < 2.0
        || video.size.1 < 2.0
        || scroll.size.0 < 2.0
        || scroll.size.1 < 2.0
    {
        return None;
    }
    intersect_logical_rects(
        LogicalRect::new(video.origin.0, video.origin.1, video.size.0, video.size.1),
        LogicalRect::new(scroll.origin.0, scroll.origin.1, scroll.size.0, scroll.size.1),
    )
}

/// 纯函数裁决原位视频块是否可继续显示原生 WebView。
///
/// 滚动导致部分越界不再卸载播放器：只要与滚动视口仍有交集就保持 Visible，由宿主把
/// 原生层裁剪到交集；完全滚出视口 / 本帧未绘制则进入 Offscreen（仅隐藏，不暂停、不重置）。
#[doc(hidden)]
pub fn evaluate_inline_video_guard(
    video: VideoViewportProbe,
    scroll: ScrollViewportProbe,
    activated_gen: u64,
    current_gen: u64,
) -> InlineVideoGuard {
    if video.paint_gen <= activated_gen {
        if current_gen >= activated_gen.saturating_add(3) {
            return InlineVideoGuard::Offscreen;
        }
        return InlineVideoGuard::WaitingFirstPaint;
    }
    if scroll.paint_gen > video.paint_gen {
        return InlineVideoGuard::Offscreen;
    }
    if inline_video_clip_rect(video, scroll).is_some() {
        InlineVideoGuard::Visible
    } else {
        InlineVideoGuard::Offscreen
    }
}

/// 本帧 `paint` 阶段判断是否必须补一帧，让下一次 `sync_snapshot_webview` 落位最新裁剪 / 位置：
/// 1) 滚动视口几何（origin / size / scale）变化或首帧初始化；
/// 2) 视频块探针与上次同步值不同（滚动后位置变化、重新进入列表）；
/// 3) 视频本帧未绘制（滚出虚拟列表）且上一帧仍在显示 → 立即隐藏，随后不再空转补帧。
#[doc(hidden)]
pub fn inline_video_needs_followup_frame(
    prev_scroll: ScrollViewportProbe,
    next_scroll: ScrollViewportProbe,
    video: VideoViewportProbe,
    synced_video: VideoViewportProbe,
    video_offscreen: bool,
    current_gen: u64,
) -> bool {
    if prev_scroll.origin != next_scroll.origin
        || prev_scroll.size != next_scroll.size
        || prev_scroll.scale != next_scroll.scale
        || prev_scroll.paint_gen == 0
    {
        return true;
    }
    let geometry_changed = video.origin != synced_video.origin
        || video.size != synced_video.size
        || video.scale != synced_video.scale;
    if geometry_changed {
        return true;
    }
    if video_offscreen {
        // 离屏后重新与滚动视口相交才补一帧恢复显示；探针未变时不空转。
        return video.paint_gen != synced_video.paint_gen
            && inline_video_clip_rect(video, next_scroll).is_some();
    }
    video.paint_gen < current_gen
}

/// 顶栏纯图标按钮的悬停气泡是否应当渲染（单一真相源，同时供 `reader_pane` 与遮挡判定复用）。
/// 气泡收在 52px 顶栏带内，网页快照 / 视频播放模式同样可以显示。
#[doc(hidden)]
pub fn should_render_reader_hover_tip(
    _mode_snapshot: bool,
    typography_open: bool,
    popup_open: bool,
) -> bool {
    !typography_open && !popup_open
}

/// 空闲回收：隐藏满 `IDLE_REAP_AFTER` 就释放。
#[doc(hidden)]
pub fn idle_expired(idle_since: Instant, now: Instant) -> bool {
    now.duration_since(idle_since) >= IDLE_REAP_AFTER
}

/// 遮挡期间冻结帧的展示载荷（供阅读区在底层铺图，消除打开浮层时的白屏）。
#[derive(Clone)]
#[doc(hidden)]
pub enum FrozenBackdrop {
    /// 无需垫底（未遮挡或尚未进入冻结绘制阶段）。
    None,
    /// 已截取的当前 WebView 可见画面（straight BGRA8 `RenderImage`）及抓取时的逻辑宽高。
    Image {
        image: Arc<gpui_kit::RenderImage>,
        size: (f32, f32),
    },
    /// 截图失败/超时或当前平台未支持截图时的温和降级占位。
    Fallback,
}

/// 异步冻结帧抓取结果。
#[doc(hidden)]
pub enum FreezeOutcome {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Ready(Arc<gpui_kit::RenderImage>),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Failed(String),
    TimedOut,
}

/// 发起一次异步冻结帧抓取后的句柄（交由 `AppView` 等待回调或超时兜底）。
#[doc(hidden)]
pub struct FreezeJob {
    pub generation: u64,
    pub item_id: String,
    pub timeout_tx: async_channel::Sender<FreezeOutcome>,
    pub rx: async_channel::Receiver<FreezeOutcome>,
}

/// `SnapshotHost::sync` 返回给 `AppView` 的同步动作。
#[derive(Default)]
#[doc(hidden)]
pub struct SyncActions {
    /// 需要异步创建 WebView。
    pub create: Option<CreateJob>,
    /// 需要异步等待冻结帧回调（带超时兜底）。
    pub freeze: Option<FreezeJob>,
    /// 冻结帧刚进入绘制帧，需要请求紧接着的下一帧把原生 WebView 隐藏。
    pub request_next_frame: bool,
}

/// `install` 的代际裁决结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum InstallVerdict {
    /// 代际一致、文章一致：可以挂回。
    Accept,
    /// 旧任务晚到（期间已挂起/换文章/销毁）：丢弃，不改当前状态。
    Stale,
    /// 当前代际但这篇文章已经不在：丢弃并把状态复位。
    Abandoned,
}

/// 纯函数裁决：避免为过期任务破坏更新一轮的状态。
#[doc(hidden)]
pub fn install_verdict(
    generation: u64,
    current: u64,
    mounted_item: Option<&str>,
    item_id: &str,
) -> InstallVerdict {
    if generation != current {
        InstallVerdict::Stale
    } else if mounted_item != Some(item_id) {
        InstallVerdict::Abandoned
    } else {
        InstallVerdict::Accept
    }
}

/// 遮挡态视频页加载裁决：遮挡期间绝不在首挂/重载路径创建或加载 autoplay 视频页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum VideoLoadGate {
    /// 不触发遮挡门控（未遮挡、非视频快照或同视频已有 live 仅需暂停隐藏）。
    Allow,
    /// 遮挡态首次挂载或创建在飞：跳过创建并作废在飞任务，解除遮挡后再创建。
    DeferCreate,
    /// 遮挡态需要重载视频页（切换视频/从挂起恢复）：先销毁旧 live，解除遮挡后再创建。
    DeferReload,
}

/// 纯函数判定当前帧是否需要因遮挡而延迟创建/重载视频页。
#[doc(hidden)]
pub fn video_load_gate(
    has_video: bool,
    occluded: bool,
    has_live: bool,
    reload_needed: bool,
) -> VideoLoadGate {
    if !has_video || !occluded {
        return VideoLoadGate::Allow;
    }
    if !has_live {
        VideoLoadGate::DeferCreate
    } else if reload_needed {
        VideoLoadGate::DeferReload
    } else {
        VideoLoadGate::Allow
    }
}

/// 仅当条目/挂载视频身份真的变化时才需要 `live.load` 整页重载。
///
/// `resume_ms` 只在首次加载页面时用于定位；播放中进度回传更新 `resume_sec` 不应触发重载。
/// 其它字段（视频文件、自动播放、封面、标题、GIF 标记）变化仍按原样重载。
#[doc(hidden)]
pub fn video_mount_changed(
    mounted_item: Option<&str>,
    mounted_video: Option<&VideoPage>,
    mounted_source_url: Option<&str>,
    frame_item: &str,
    frame_video: Option<&VideoPage>,
    frame_source_url: Option<&str>,
) -> bool {
    if mounted_item != Some(frame_item) || mounted_source_url != frame_source_url {
        return true;
    }
    match (mounted_video, frame_video) {
        (None, None) => false,
        (Some(a), Some(b)) => {
            !(a == b
                || (a.video_id == b.video_id
                    && a.file == b.file
                    && a.poster == b.poster
                    && a.title == b.title
                    && a.autoplay == b.autoplay
                    && a.is_gif == b.is_gif
                    && a.native_controls == b.native_controls))
        }
        _ => true,
    }
}

/// 已经下发给原生 WebView 的状态：避免每帧重复 `set_bounds`/`set_visible`/`set_clip_rects`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct AppliedState {
    rect: Option<(i32, i32, u32, u32)>,
    visible: Option<bool>,
    /// 已下发的原生裁剪（物理像素、相对 WebView 左上角）；`None` 表示未裁剪。
    clip: Option<Option<Vec<(i32, i32, u32, u32)>>>,
}

impl AppliedState {
    /// 算出本帧真正需要下发的尺寸 / 可见性动作，并把记录推进到目标值。
    #[doc(hidden)]
    pub fn plan(&mut self, physical: (i32, i32, u32, u32), visible: bool) -> (bool, bool) {
        let set_rect = self.rect != Some(physical);
        let set_visible = self.visible != Some(visible);
        if set_rect {
            self.rect = Some(physical);
        }
        if set_visible {
            self.visible = Some(visible);
        }
        (set_rect, set_visible)
    }

    /// 算出原生裁剪区域是否变化（`None` = 完整不裁剪；`Some(vec![])` = 完全隐藏）。
    #[doc(hidden)]
    pub fn plan_clip(&mut self, clip: Option<Vec<(i32, i32, u32, u32)>>) -> bool {
        if self.clip.as_ref() == Some(&clip) {
            return false;
        }
        self.clip = Some(clip);
        true
    }

    /// 状态未知：下一次必须把尺寸、可见性与裁剪全部重新下发。
    #[doc(hidden)]
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[doc(hidden)]
    pub fn visible(&self) -> Option<bool> {
        self.visible
    }
}

struct FrozenFrame {
    image: Arc<gpui_kit::RenderImage>,
    size: (f32, f32),
}

enum FreezeState {
    None,
    Capturing {
        generation: u64,
        item_id: String,
        size: (f32, f32),
    },
    ReadyToPaint { frame: Option<FrozenFrame> },
    PaintedPendingHide { frame: Option<FrozenFrame> },
    Frozen { frame: Option<FrozenFrame> },
}

impl Default for FreezeState {
    fn default() -> Self {
        Self::None
    }
}

/// `FreezeController::step` 返回的单步决策。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct FreezeStep {
    /// 本帧应下发给原生 WebView 的可见性。
    pub effective_visible: bool,
    /// 需要立刻发起异步抓取的代际号。
    pub start_capture: Option<u64>,
    /// 需要请求紧接着的下一帧以完成隐藏切换。
    pub request_next_frame: bool,
    /// 刚进入遮挡冻结：必须同步暂停内嵌视频（防止隐藏后声音继续播放）。
    pub pause_video: bool,
}

/// 与平台无关的冻结帧状态机（可完全脱离真实 WebView 单测）。
#[derive(Default)]
#[doc(hidden)]
pub struct FreezeController {
    state: FreezeState,
    generation: u64,
    retired_images: Vec<Arc<gpui_kit::RenderImage>>,
}

impl FreezeController {
    /// 按当前遮挡状态推进一帧。
    #[doc(hidden)]
    pub fn step(
        &mut self,
        occluded: bool,
        can_capture_live: bool,
        item_id: &str,
        logical_size: (f32, f32),
    ) -> FreezeStep {
        if !occluded {
            self.clear();
            return FreezeStep {
                effective_visible: true,
                start_capture: None,
                request_next_frame: false,
                pause_video: false,
            };
        }

        match std::mem::replace(&mut self.state, FreezeState::None) {
            FreezeState::None => {
                if can_capture_live {
                    self.generation += 1;
                    let generation = self.generation;
                    self.state = FreezeState::Capturing {
                        generation,
                        item_id: item_id.to_string(),
                        size: logical_size,
                    };
                    FreezeStep {
                        effective_visible: true,
                        start_capture: Some(generation),
                        request_next_frame: false,
                        pause_video: true,
                    }
                } else {
                    self.state = FreezeState::Frozen { frame: None };
                    FreezeStep {
                        effective_visible: false,
                        start_capture: None,
                        request_next_frame: false,
                        pause_video: true,
                    }
                }
            }
            FreezeState::Capturing {
                generation,
                item_id,
                size,
            } => {
                self.state = FreezeState::Capturing {
                    generation,
                    item_id,
                    size,
                };
                FreezeStep {
                    effective_visible: true,
                    start_capture: None,
                    request_next_frame: false,
                    pause_video: false,
                }
            }
            FreezeState::ReadyToPaint { frame } => {
                self.state = FreezeState::PaintedPendingHide { frame };
                FreezeStep {
                    effective_visible: true,
                    start_capture: None,
                    request_next_frame: true,
                    pause_video: false,
                }
            }
            FreezeState::PaintedPendingHide { frame } => {
                self.state = FreezeState::Frozen { frame };
                FreezeStep {
                    effective_visible: false,
                    start_capture: None,
                    request_next_frame: false,
                    pause_video: false,
                }
            }
            FreezeState::Frozen { frame } => {
                self.state = FreezeState::Frozen { frame };
                FreezeStep {
                    effective_visible: false,
                    start_capture: None,
                    request_next_frame: false,
                    pause_video: false,
                }
            }
        }
    }

    /// 发起平台截图失败时立刻降级，避免弹窗被原生 WebView 挡住。
    pub(crate) fn abort_capture_to_fallback(&mut self, generation: u64) {
        if matches!(self.state, FreezeState::Capturing { generation: cur, .. } if cur == generation)
        {
            self.generation += 1;
            self.state = FreezeState::Frozen { frame: None };
        }
    }

    /// 异步截图回调（或超时兜底）到达；过期代际安全丢弃，返回是否触发了有效状态推进。
    #[doc(hidden)]
    pub fn finish(
        &mut self,
        generation: u64,
        item_id: &str,
        outcome: FreezeOutcome,
    ) -> bool {
        let captured_size = match &self.state {
            FreezeState::Capturing {
                generation: cur_gen,
                item_id: cur_item,
                size,
            } if *cur_gen == generation && cur_item == item_id => *size,
            _ => {
                drop(outcome);
                return false;
            }
        };
        let frame = match outcome {
            FreezeOutcome::Ready(image) => Some(FrozenFrame {
                image,
                size: captured_size,
            }),
            FreezeOutcome::Failed(err) => {
                trace(format!("freeze capture failed: {err}"));
                None
            }
            FreezeOutcome::TimedOut => {
                trace("freeze capture timed out; falling back to hide");
                None
            }
        };
        self.state = FreezeState::ReadyToPaint { frame };
        true
    }

    /// 供阅读区底层 `render_snapshot_body` 读取当前冻结帧垫图。
    #[doc(hidden)]
    pub fn backdrop(&self) -> FrozenBackdrop {
        match &self.state {
            FreezeState::None | FreezeState::Capturing { .. } => FrozenBackdrop::None,
            FreezeState::ReadyToPaint { frame }
            | FreezeState::PaintedPendingHide { frame }
            | FreezeState::Frozen { frame } => match frame {
                Some(frozen) => FrozenBackdrop::Image {
                    image: frozen.image.clone(),
                    size: frozen.size,
                },
                None => FrozenBackdrop::Fallback,
            },
        }
    }

    /// 清理冻结帧并推进代际：任何曾持有过的纹理全部转入 `retired_images` 供 `drop_image` 释放。
    #[doc(hidden)]
    pub fn clear(&mut self) {
        let had_state = !matches!(self.state, FreezeState::None);
        if had_state {
            self.generation += 1;
        }
        let prev = std::mem::replace(&mut self.state, FreezeState::None);
        match prev {
            FreezeState::ReadyToPaint { frame: Some(f) }
            | FreezeState::PaintedPendingHide { frame: Some(f) }
            | FreezeState::Frozen { frame: Some(f) } => {
                self.retired_images.push(f.image);
            }
            _ => {}
        }
    }

    /// 取出全部待释放的旧冻结帧纹理。
    #[doc(hidden)]
    pub fn drain_retired(&mut self) -> Vec<Arc<gpui_kit::RenderImage>> {
        std::mem::take(&mut self.retired_images)
    }
}

pub fn physical_rect(rect: (f64, f64, f64, f64), scale: f32) -> (i32, i32, u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    // 四条边各自吸附到物理像素，避免 origin 与 size 分别取整造成右/下边错位 1px。
    let left = (rect.0 * scale).round() as i32;
    let top = (rect.1 * scale).round() as i32;
    let right = ((rect.0 + rect.2.max(0.0)) * scale).round() as i32;
    let bottom = ((rect.1 + rect.3.max(0.0)) * scale).round() as i32;
    (
        left,
        top,
        (right - left).max(0) as u32,
        (bottom - top).max(0) as u32,
    )
}

/// 把绝对逻辑裁剪矩形换算成相对原生 WebView 的物理像素矩形列表；
/// 覆盖整个 WebView 时返回 `None`（不裁剪），无可见区域时返回 `Some(vec![])`（隐藏）。
pub fn local_clip_rects(
    physical: (i32, i32, u32, u32),
    clip_rects: &[(f64, f64, f64, f64)],
    scale: f32,
) -> Option<Vec<(i32, i32, u32, u32)>> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    let (px, py, pw, ph) = (
        physical.0,
        physical.1,
        physical.2 as i64,
        physical.3 as i64,
    );
    let mut out: Vec<(i32, i32, u32, u32)> = Vec::new();
    for &(x, y, w, h) in clip_rects {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            continue;
        }
        let left = ((x * scale).round() as i64 - px as i64).clamp(0, pw);
        let top = ((y * scale).round() as i64 - py as i64).clamp(0, ph);
        let right = (((x + w) * scale).round() as i64 - px as i64).clamp(0, pw);
        let bottom = (((y + h) * scale).round() as i64 - py as i64).clamp(0, ph);
        if right > left && bottom > top {
            out.push((left as i32, top as i32, (right - left) as u32, (bottom - top) as u32));
        }
    }
    out.sort_unstable();
    out.dedup();
    if out.len() == 1 && out[0] == (0, 0, physical.2, physical.3) {
        return None;
    }
    Some(out)
}
