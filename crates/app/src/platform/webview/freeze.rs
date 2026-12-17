//! 遮挡矩阵、冻结帧状态机、代际裁决与原生属性差分计划（纯平台无关逻辑）。

use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use super::protocol::{MountedSnapshot, trace, VideoPage};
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
        || input.hover_tip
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

/// 原位视频块的视口越界裁决：任何越界或滚出虚拟列表都必须立即退回封面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum InlineVideoGuard {
    /// 刚刚激活，等待首帧 canvas 探针上报真实位置。
    WaitingFirstPaint,
    /// 完整落在阅读滚动容器可视区内，允许挂载与对齐原生 WebView。
    Visible,
    /// 本帧未绘制（已滚出虚拟列表）或任一边越出滚动视口：立即卸载退回封面。
    UnloadOutOfBounds,
}

/// 纯函数裁决原位视频块是否可继续持有原生 WebView。
///
/// 触发 `UnloadOutOfBounds` 的条件：
/// 1) 激活后超过 2 帧仍未绘制；
/// 2) 滚动容器已进入更新一帧，但视频块本帧未绘制（已滚出虚拟列表）；
/// 3) 视频块或滚动容器尺寸无效；
/// 4) 视频块任一边越出 `scroll` 可视区（`top < scroll.top` 或 `bottom > scroll.bottom` 等），
///    彻底杜绝原生子窗口覆盖顶部 52px 工具栏或底部标签栏。
#[doc(hidden)]
pub fn evaluate_inline_video_guard(
    video: VideoViewportProbe,
    scroll: ScrollViewportProbe,
    activated_gen: u64,
    current_gen: u64,
) -> InlineVideoGuard {
    if video.paint_gen <= activated_gen {
        if current_gen >= activated_gen.saturating_add(3) {
            return InlineVideoGuard::UnloadOutOfBounds;
        }
        return InlineVideoGuard::WaitingFirstPaint;
    }
    if scroll.paint_gen > video.paint_gen {
        return InlineVideoGuard::UnloadOutOfBounds;
    }
    if video.size.0 < 2.0 || video.size.1 < 2.0 || scroll.size.0 < 2.0 || scroll.size.1 < 2.0 {
        return InlineVideoGuard::UnloadOutOfBounds;
    }
    let eps = 0.5;
    let v_left = video.origin.0;
    let v_top = video.origin.1;
    let v_right = video.origin.0 + video.size.0;
    let v_bottom = video.origin.1 + video.size.1;
    let s_left = scroll.origin.0;
    let s_top = scroll.origin.1;
    let s_right = scroll.origin.0 + scroll.size.0;
    let s_bottom = scroll.origin.1 + scroll.size.1;
    if v_top < s_top - eps
        || v_bottom > s_bottom + eps
        || v_left < s_left - eps
        || v_right > s_right + eps
    {
        return InlineVideoGuard::UnloadOutOfBounds;
    }
    InlineVideoGuard::Visible
}

/// 本帧 `prepaint` 完成后（在 `scroll_probe` 的 `paint` 阶段）判断是否必须请求下一帧，
/// 以确保下一次 `sync_snapshot_webview` 立即执行 `evaluate_inline_video_guard`：
/// 1) 滚动视口几何（origin / size / scale）变化或首帧初始化；
/// 2) 活跃视频本帧未更新 `paint_gen`（已滚出虚拟列表或尚在等待首帧绘制）；
/// 3) 视频本帧矩形已越出滚动视口（如缩窗导致底边裁切），避免停帧悬空穿透底栏。
#[doc(hidden)]
pub fn inline_video_needs_followup_frame(
    prev_scroll: ScrollViewportProbe,
    next_scroll: ScrollViewportProbe,
    video: VideoViewportProbe,
    current_gen: u64,
) -> bool {
    if prev_scroll.origin != next_scroll.origin
        || prev_scroll.size != next_scroll.size
        || prev_scroll.scale != next_scroll.scale
        || prev_scroll.paint_gen == 0
    {
        return true;
    }
    if video.paint_gen < current_gen {
        return true;
    }
    let eps = 0.5;
    video.origin.1 < next_scroll.origin.1 - eps
        || video.origin.1 + video.size.1 > next_scroll.origin.1 + next_scroll.size.1 + eps
        || video.origin.0 < next_scroll.origin.0 - eps
        || video.origin.0 + video.size.0 > next_scroll.origin.0 + next_scroll.size.0 + eps
}

/// 激活原位视频首帧若仅部分露出可视区（例如底边略超出滚动视口下缘），
/// 返回把该视频块完整滚入视口所需的垂直滚动增量（正值向下滚、负值向上滚）；
/// 已在视口内、视频高于视口或矩形无效时返回 `None`。
#[doc(hidden)]
pub fn inline_video_reveal_scroll_delta(
    video: VideoViewportProbe,
    scroll: ScrollViewportProbe,
) -> Option<f32> {
    if video.size.0 < 2.0 || video.size.1 < 2.0 || scroll.size.0 < 2.0 || scroll.size.1 < 2.0 {
        return None;
    }
    if video.size.1 > scroll.size.1 - 1.0 {
        return None;
    }
    let eps = 0.5;
    let margin = 8.0_f32.min((scroll.size.1 - video.size.1) * 0.5);
    let v_top = video.origin.1;
    let v_bottom = video.origin.1 + video.size.1;
    let s_top = scroll.origin.1;
    let s_bottom = scroll.origin.1 + scroll.size.1;
    if v_bottom > s_bottom + eps {
        let max_dy = (v_top - s_top).max(0.0);
        let need = (v_bottom - s_bottom) + margin;
        Some(need.min(max_dy).max(v_bottom - s_bottom))
    } else if v_top < s_top - eps {
        let max_up = (s_bottom - v_bottom).max(0.0);
        let need = (s_top - v_top) + margin;
        Some(-(need.min(max_up).max(s_top - v_top)))
    } else {
        None
    }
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

/// 同一播放实例的身份：同条目内的同一视频、同一资源（本地文件或远程直链）与同一尝试编号。
///
/// `autoplay`、`resume_ms`、`poster`、`title` 只是加载新页时的一次性参数：
/// 运行中暂停/继续、进度回传或灯箱开合刷新它们，不构成新的播放实例，
/// 既不应触发整页重载，也不应让在飞在线分段失效。
pub(crate) fn same_playback_identity(a: &VideoPage, b: &VideoPage) -> bool {
    a.video_id == b.video_id
        && a.file == b.file
        && a.remote_url == b.remote_url
        && a.attempt == b.attempt
        && a.is_gif == b.is_gif
}

/// 授权快照是否仍对应当前同一播放/挂载：条目、目录根、来源页、白名单、页面代次
/// 与视频播放身份全部一致才算有效；元数据刷新不改变授权结论。
pub(crate) fn same_mount_authorization(a: &MountedSnapshot, b: &MountedSnapshot) -> bool {
    a.item_id == b.item_id
        && a.files_root == b.files_root
        && a.source_url == b.source_url
        && a.allowed_file == b.allowed_file
        && a.video_generation == b.video_generation
        && match (a.video.as_ref(), b.video.as_ref()) {
            (None, None) => true,
            (Some(va), Some(vb)) => same_playback_identity(va, vb),
            _ => false,
        }
}

/// 仅当条目/挂载视频身份真的变化时才需要 `live.load` 整页重载。
///
/// 播放身份复用 `same_playback_identity`：同一视频的 `autoplay`（暂停/继续）、
/// `resume_ms`（播放进度与灯箱开合刷新）与 `poster`/`title` 只是加载参数，不得触发重载；
/// 换条目、换视频文件/直链、重试尝试编号或 GIF 标记变化仍重载。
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
        (Some(a), Some(b)) => !same_playback_identity(a, b),
        _ => true,
    }
}

/// 已经下发给原生 WebView 的状态：避免每帧重复 `set_bounds`/`set_visible`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct AppliedState {
    rect: Option<(i32, i32, u32, u32)>,
    visible: Option<bool>,
    /// 已下发的原生子窗口圆角（物理像素）：外层 `None` = 尚未下发，内层 `None` = 方角。
    radius: Option<Option<u32>>,
}

impl AppliedState {
    /// 算出本帧真正需要下发的动作，并把记录推进到目标值。
    #[doc(hidden)]
    pub fn plan(
        &mut self,
        physical: (i32, i32, u32, u32),
        visible: bool,
        radius: Option<u32>,
    ) -> (bool, bool, bool) {
        let set_rect = self.rect != Some(physical);
        let set_visible = self.visible != Some(visible);
        let set_radius = self.radius != Some(radius) || (radius.is_some() && set_rect);
        if set_rect {
            self.rect = Some(physical);
        }
        if set_visible {
            self.visible = Some(visible);
        }
        if set_radius {
            self.radius = Some(radius);
        }
        (set_rect, set_visible, set_radius)
    }

    /// 状态未知：下一次必须把尺寸与可见性全部重新下发。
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

pub(super) fn physical_rect(rect: (f64, f64, f64, f64), scale: f32) -> (i32, i32, u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    (
        (rect.0 * scale).round() as i32,
        (rect.1 * scale).round() as i32,
        (rect.2 * scale).round().max(0.0) as u32,
        (rect.3 * scale).round().max(0.0) as u32,
    )
}
