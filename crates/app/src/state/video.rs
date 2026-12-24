//! Video download, playback, and engine state owned by the main window.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use std::path::PathBuf;

use crate::platform::webview::{ScrollViewportProbe, VideoViewportProbe};
use crate::ui::image_viewer::ViewerRect;
use crate::{VideoDlUi, VideoEngineInstallUi, api::ItemId, bg};

/// 条目内单条视频的唯一键：`(item_id, video_id)`。
/// 列表卡/菜单未指定具体槽位时 `video_id` 为空串（代表条目的首条视频）。
pub(crate) type VideoKey = (ItemId, String);

/// 主动取消下载前的确认信息（复用中断确认弹窗，不触发退出流程）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoCancelConfirm {
    pub item_id: ItemId,
    pub video_id: String,
    pub is_first_video: bool,
    pub title: String,
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// 预览层（Gallery 视频 / 外部仓库文件夹视频 / Apple 照片视频）独立播放的视频。
///
/// 与阅读器原位视频互斥，共用同一个原生 WebView 单例；打开预览时按需激活，
/// 关闭 / 切图 / 离开预览立即卸载。
#[derive(Clone, Debug)]
pub(crate) struct StandaloneVideo {
    /// 稳定键：用于续播进度与去重（gallery:<id> / quiet:<rel> / apple:<local_id>）。
    pub key: String,
    /// 传给 WebView 的条目标识（URL 段，必须 URL 安全）。
    pub mount_id: String,
    /// 播放页内的 video_id（通常 v0）。
    pub video_id: String,
    pub title: String,
    /// 视频文件绝对路径。
    pub file: PathBuf,
    /// 本地协议挂载根（文件必须位于该目录下）。
    pub files_root: PathBuf,
    /// 可选封面相对路径（给 video_page_for，如 `files/poster.jpg`）。
    pub poster_cover: Option<String>,
    /// 是否创建后自动播放。
    pub autoplay: bool,
    /// 激活时固化的续播秒数。
    pub resume_sec: Option<f64>,
    /// 激活当帧的 `paint_gen`。
    pub activated_gen: u64,
    pub width: u32,
    pub height: u32,
}

pub(crate) struct VideoState {
    pub downloads: HashMap<VideoKey, VideoDlUi>,
    pub failures: HashMap<VideoKey, String>,
    pub engines: Option<std::result::Result<bg::VideoEnginesReport, String>>,
    pub install: Option<VideoEngineInstallUi>,
    /// 上次引擎安装/导入的失败原因：持久留在卡片下方，直到重试成功。
    pub install_error: Option<String>,
    /// 正在从本地文件导入引擎（防重复触发）。
    pub importing: bool,
    /// 代理「测试连接」进行中。
    pub proxy_request: Option<u64>,
    /// 代理「测试连接」结果（中文人话）。
    pub proxy_result: Option<std::result::Result<String, String>>,
    /// 点了「下载视频」却缺引擎的待下载 `(item_id, video_id)`：组件装好后自动续下。
    pub pending_download: Option<VideoKey>,
    /// 全软件单例活跃播放视频；切换条目/空间/快照或点另一个视频时自动卸载旧实例。
    pub active_video: Option<VideoKey>,
    /// 激活时固化的续播秒数（播放期不再改动，避免 `timeupdate` 触发 WebView 重载）。
    pub active_video_resume_sec: Option<f64>,
    /// 激活当帧的 `paint_gen`，用于区分「尚未首帧绘制」与「已滚出虚拟列表」。
    pub active_video_activated_gen: u64,
    /// 原位视频当前是否完全滚出滚动视口 / 本帧未绘制（仅隐藏原生层，不卸载播放器）。
    pub active_video_offscreen: bool,
    /// 上一次同步给原生层使用的视频几何探针（用于判断是否需要补一帧落位最新裁剪）。
    pub video_synced_probe: VideoViewportProbe,
    /// 内嵌播放启动前/启动期的错误提示（如本地文件失联或原生播放器初始化失败），供原位卡片展示兜底入口。
    pub inline_play_error: Option<(VideoKey, String)>,
    /// 最近一次活跃视频键（接收卸载瞬间晚到的 `pagehide` 进度回传）。
    pub last_active_video: Option<VideoKey>,
    /// 每条视频的内存态续播进度（秒），滚出卸载后再次点击直接续播。
    pub resume_sec: HashMap<VideoKey, f64>,
    /// 主窗口每帧递增的渲染帧号，配对 canvas 探针判定视频块本帧是否可见。
    pub paint_gen: u64,
    /// 当前活跃原位视频块的最新几何探针。
    pub video_rect_probe: Rc<Cell<VideoViewportProbe>>,
    /// InlineVideo 菜单根容器最新实测逻辑矩形（原生 WebView 裁剪排除优先于计划估算）。
    pub inline_video_menu_bounds: Rc<Cell<Option<ViewerRect>>>,
    /// 阅读正文滚动容器的最新几何探针。
    pub scroll_rect_probe: Rc<Cell<ScrollViewportProbe>>,
    /// 右下角 38px 磨砂安静进度小球 & 跨页完成轻提示状态机。
    pub orb: crate::ui::video::DownloadOrbState,
    /// 下载中关闭窗口温和拦截弹窗开关与快照计数。
    pub close_guard_open: bool,
    pub close_guard_count: usize,
    /// 用户在拦截弹窗中明确点「中断并退出」后置 true，放行本次关窗。
    pub allow_close_with_downloads: bool,
    /// 已点「中断并退出」，正在后台等待活跃下载停止并清理临时文件（防重入）。
    pub close_guard_aborting: bool,
    /// 清理期间是否又开始了新下载：完成清理时不得把旧的一次性放行继承给新下载。
    abort_download_started: bool,
    /// 居中高清视频放大灯箱（开启时 WebView 脱离正文滚动区，贴合灯箱居中矩形）。
    pub lightbox: Option<VideoKey>,
    /// 播放期由 `<video>` `loadedmetadata` 实测回报的真实像素宽高（用于缺尺寸元数据零黑边贴合）。
    pub probed_dims: HashMap<VideoKey, (u32, u32)>,
    /// 跨页点「直达播放」等待正文加载完成后自动激活的目标 `(item_id, video_id, autoplay)`。
    pub pending_jump_play: Option<(ItemId, String, bool)>,
    /// 预览层独立播放的活跃视频（与阅读器原位视频互斥）。
    pub standalone: Option<StandaloneVideo>,
    /// 预览层视频的内存续播进度（秒），按 `StandaloneVideo::key` 索引。
    pub standalone_resume: HashMap<String, f64>,
    /// 用户主动中断后的槽位标记：原位状态行显示「已中断，文章和封面已保留」+ 重试。
    pub stopped: HashSet<VideoKey>,
    /// 会话级视频下载完成记录：与临时任务卡（orb.tasks）生命周期解耦，
    /// 收起/关闭完成卡、跨页直达或点「播放本地视频」后原位完成行仍然保留。
    pub completed: HashSet<VideoKey>,
    /// 当前活跃原位/灯箱视频的实时播放位置、总时长与播放态（宿主控制条实时驱动）。
    pub playback_sec: f64,
    pub playback_duration_ms: u64,
    pub playback_playing: bool,
    /// 主动取消下载的确认弹窗目标（与退出保护共用同一弹窗外观）。
    pub cancel_confirm: Option<VideoCancelConfirm>,
}

impl Default for VideoState {
    fn default() -> Self {
        Self {
            downloads: HashMap::new(),
            failures: HashMap::new(),
            engines: None,
            install: None,
            install_error: None,
            importing: false,
            proxy_request: None,
            proxy_result: None,
            pending_download: None,
            active_video: None,
            active_video_resume_sec: None,
            active_video_activated_gen: 0,
            active_video_offscreen: false,
            video_synced_probe: VideoViewportProbe::default(),
            inline_play_error: None,
            last_active_video: None,
            resume_sec: HashMap::new(),
            paint_gen: 0,
            video_rect_probe: Rc::new(Cell::new(VideoViewportProbe::default())),
            inline_video_menu_bounds: Rc::new(Cell::new(None)),
            scroll_rect_probe: Rc::new(Cell::new(ScrollViewportProbe::default())),
            orb: crate::ui::video::DownloadOrbState::default(),
            close_guard_open: false,
            close_guard_count: 0,
            allow_close_with_downloads: false,
            close_guard_aborting: false,
            abort_download_started: false,
            lightbox: None,
            probed_dims: HashMap::new(),
            pending_jump_play: None,
            standalone: None,
            standalone_resume: HashMap::new(),
            stopped: HashSet::new(),
            completed: HashSet::new(),
            playback_sec: 0.0,
            playback_duration_ms: 0,
            playback_playing: false,
            cancel_confirm: None,
        }
    }
}

impl VideoState {
    pub(crate) fn finish_proxy_test(&mut self, request_id: u64, same_config: bool,
        result: std::result::Result<String, String>) {
        if self.proxy_request == Some(request_id) {
            self.proxy_request = None;
            self.proxy_result = same_config.then_some(result);
        }
    }

    pub(crate) fn reset_for_library(&mut self) {
        // 切库后旧条目 ID 失去意义，挂起与活跃播放必须一起清空。
        self.clear_pending();
        self.deactivate_video();
        self.last_active_video = None;
        self.resume_sec.clear();
        self.downloads.clear();
        self.failures.clear();
        self.orb.clear();
        self.close_guard_open = false;
        self.close_guard_count = 0;
        self.allow_close_with_downloads = false;
        self.close_guard_aborting = false;
        self.abort_download_started = false;
        self.lightbox = None;
        self.probed_dims.clear();
        self.pending_jump_play = None;
        self.inline_video_menu_bounds.set(None);
        self.standalone = None;
        self.standalone_resume.clear();
        self.stopped.clear();
        self.completed.clear();
        self.playback_sec = 0.0;
        self.playback_duration_ms = 0;
        self.playback_playing = false;
        self.cancel_confirm = None;
    }

    /// 激活预览层独立视频（自动卸载阅读器原位视频，确保单声）。
    pub(crate) fn activate_standalone(&mut self, mut video: StandaloneVideo) {
        self.deactivate_video();
        self.lightbox = None;
        video.activated_gen = self.paint_gen;
        video.resume_sec = self
            .standalone_resume
            .get(&video.key)
            .copied()
            .filter(|sec| *sec > 0.05);
        self.standalone = Some(video);
        self.video_rect_probe.set(VideoViewportProbe::default());
    }

    /// 卸载预览层独立视频（保留 `standalone_resume` 供再次打开续播）。
    pub(crate) fn deactivate_standalone(&mut self) {
        self.standalone = None;
        self.video_rect_probe.set(VideoViewportProbe::default());
    }

    /// 进入「中断并退出」清理态：取消全部在飞下载并返回涉及的条目 ID；重入返回 `None`。
    pub(crate) fn begin_close_abort(&mut self) -> Option<Vec<ItemId>> {
        if self.close_guard_aborting {
            return None;
        }
        let ids = self.cancel_all_active_downloads();
        self.orb.clear();
        self.allow_close_with_downloads = false;
        self.close_guard_aborting = true;
        self.abort_download_started = false;
        Some(ids)
    }

    /// 后台清理完成后放行关窗：只有清理期间没有新下载启动时才授予一次性放行。
    pub(crate) fn finish_close_abort(&mut self) {
        let grant = self.close_guard_aborting
            && !self.abort_download_started
            && !self.has_active_downloads();
        self.close_guard_aborting = false;
        self.close_guard_open = false;
        self.abort_download_started = false;
        if grant {
            self.allow_close_with_downloads = true;
        } else {
            self.allow_close_with_downloads = false;
        }
    }

    /// 新下载开始：此前「中断并退出」的一次性放行不得沿用到新下载。
    pub(crate) fn note_download_started(&mut self) {
        self.allow_close_with_downloads = false;
        if self.close_guard_aborting {
            self.abort_download_started = true;
        }
    }

    /// 是否有活跃的视频下载任务（主窗口关窗拦截与小球显隐共用）。
    pub(crate) fn has_active_downloads(&self) -> bool {
        !self.downloads.is_empty() || self.orb.active_count() > 0
    }

    /// 活跃视频下载数量。
    pub(crate) fn active_download_count(&self) -> usize {
        self.downloads.len().max(self.orb.active_count())
    }

    /// 强制中止全部在飞视频下载，返回涉及的条目 ID（供后台清理 `.video-dl` 与 `.part` 残片）。
    pub(crate) fn cancel_all_active_downloads(&mut self) -> Vec<ItemId> {
        self.pending_download = None;
        let mut ids: Vec<ItemId> = Vec::new();
        for ((id, _), dl) in self.downloads.iter_mut() {
            dl.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            dl.cancelling = true;
            dl.auto_play = false;
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        for task in &self.orb.tasks {
            if task.is_active() && !ids.contains(&task.item_id) {
                ids.push(task.item_id.clone());
            }
        }
        self.downloads.clear();
        ids
    }

    /// 激活单例原位播放：自动替换上一条活跃视频，并快照其续播秒数。
    pub(crate) fn activate_video(&mut self, item_id: ItemId, video_id: String) {
        let key = (item_id, video_id);
        let resume = self.resume_sec.get(&key).copied().filter(|s| *s > 0.05);
        self.active_video = Some(key.clone());
        self.last_active_video = Some(key);
        self.active_video_resume_sec = resume;
        self.active_video_activated_gen = self.paint_gen;
        self.active_video_offscreen = false;
        self.video_synced_probe = VideoViewportProbe::default();
        self.inline_play_error = None;
        self.playback_sec = resume.unwrap_or(0.0);
        self.playback_duration_ms = 0;
        self.playback_playing = false;
        self.video_rect_probe.set(VideoViewportProbe::default());
    }

    /// 卸载当前活跃视频退回高清封面（保留 `resume_sec` 供下次续播）。
    pub(crate) fn deactivate_video(&mut self) {
        self.active_video = None;
        self.active_video_resume_sec = None;
        self.active_video_offscreen = false;
        self.video_synced_probe = VideoViewportProbe::default();
        self.inline_play_error = None;
        self.playback_sec = 0.0;
        self.playback_duration_ms = 0;
        self.playback_playing = false;
        self.video_rect_probe.set(VideoViewportProbe::default());
    }

    /// 查询某条目指定视频的球/任务卡任务快照（首条视频兼容空槽键）。
    pub(crate) fn task_for(
        &self,
        item_id: &str,
        video_id: &str,
        is_first_video: bool,
    ) -> Option<&crate::ui::video::DownloadOrbTask> {
        self.orb.task_for(item_id, video_id, is_first_video)
    }

    /// 记录某槽位被用户主动中断。
    pub(crate) fn mark_stopped(&mut self, item_id: &ItemId, video_id: &str) {
        self.stopped.insert((item_id.clone(), video_id.to_string()));
    }

    /// 记录某槽位本次会话下载完成（含真实落盘视频 ID 与任务槽位键）。
    pub(crate) fn mark_completed(&mut self, item_id: &ItemId, video_id: &str) {
        self.completed.insert((item_id.clone(), video_id.to_string()));
    }

    /// 新一次下载尝试开始前，同时清除旧的中断标记与完成记录。
    pub(crate) fn clear_attempt_marks(
        &mut self,
        item_id: &ItemId,
        video_id: &str,
        is_first_video: bool,
    ) {
        self.clear_stopped_slot(item_id, video_id, is_first_video);
        self.clear_done_slot(item_id, video_id, is_first_video);
    }

    /// 开始下载时按槽位清理尝试标记：只有首条视频才连带清理 `(id, "")` 与首条 ID 两个别名，
    /// 开始/重试 v2 绝不清 v1 的中断或完成记录。
    pub(crate) fn clear_attempt_marks_for_start(
        &mut self,
        item_id: &ItemId,
        key_video_id: &str,
        first_video_id: Option<&str>,
    ) {
        let is_first = key_video_id.is_empty() || first_video_id == Some(key_video_id);
        self.clear_attempt_marks(item_id, key_video_id, is_first);
        if is_first && let Some(first) = first_video_id {
            self.clear_attempt_marks(item_id, first, false);
        }
    }

    /// 删除本地视频成功后按实际被删槽位清完成记录：首条槽位同时清空键别名，其它视频不受影响。
    pub(crate) fn clear_deleted_done_slot(
        &mut self,
        item_id: &ItemId,
        deleted_video_id: &str,
        first_video_id: Option<&str>,
    ) {
        let vid = deleted_video_id.trim();
        if vid.is_empty() {
            // 解析不到实际被删槽位时不得扩大清理范围。
            return;
        }
        let is_first = first_video_id.map_or(vid == "v0", |first| first == vid);
        self.clear_done_slot(item_id, vid, is_first);
    }

    /// 清除某槽位的完成记录（重新下载、删除本地视频、条目移除时调用）。
    pub(crate) fn clear_done_slot(
        &mut self,
        item_id: &ItemId,
        video_id: &str,
        is_first_video: bool,
    ) {
        self.completed.retain(|(id, vid)| {
            id != item_id
                || (vid != video_id && !(is_first_video && vid.is_empty()))
        });
    }

    /// 查询某槽位是否有本次会话完成记录（首条视频兼容空槽键）。
    pub(crate) fn done_for(
        &self,
        item_id: &str,
        video_id: &str,
        is_first_video: bool,
    ) -> bool {
        self.completed.contains(&(item_id.to_string(), video_id.to_string()))
            || (is_first_video
                && self.completed.contains(&(item_id.to_string(), String::new())))
    }

    /// 清除某槽位的中断标记（重新下载/彻底删除时调用）。
    pub(crate) fn clear_stopped_slot(
        &mut self,
        item_id: &ItemId,
        video_id: &str,
        is_first_video: bool,
    ) {
        self.stopped
            .retain(|(id, vid)| id != item_id || (vid != video_id && !(is_first_video && vid.is_empty())));
    }

    /// 查询某槽位是否处于用户主动中断态（首条视频兼容空槽键）。
    pub(crate) fn stopped_for(
        &self,
        item_id: &str,
        video_id: &str,
        is_first_video: bool,
    ) -> bool {
        self.stopped.contains(&(item_id.to_string(), video_id.to_string()))
            || (is_first_video && self.stopped.contains(&(item_id.to_string(), String::new())))
    }

    /// 记录原位内嵌播放失败原因（同时卸载活跃槽位，保留错误卡片供用户点「用系统播放器打开」）。
    pub(crate) fn set_inline_play_error(&mut self, item_id: ItemId, video_id: String, reason: String) {
        self.deactivate_video();
        self.inline_play_error = Some(((item_id, video_id), reason));
    }

    /// 查询指定视频块的内嵌播放错误原因。
    pub(crate) fn inline_play_error_for(&self, item_id: &str, video_id: &str) -> Option<&str> {
        self.inline_play_error
            .as_ref()
            .filter(|((aid, avid), _)| aid == item_id && avid == video_id)
            .map(|(_, msg)| msg.as_str())
    }

    /// 清除指定视频块的内嵌播放错误提示。
    pub(crate) fn clear_inline_play_error(&mut self) {
        self.inline_play_error = None;
    }

    /// 记录播放页回传的当前秒数（收到 `ended` 传 0 会清掉缓存）。
    pub(crate) fn record_progress(&mut self, video_id: &str, sec: f64) {
        if !sec.is_finite() || sec < 0.0 {
            return;
        }
        let target = self
            .active_video
            .as_ref()
            .filter(|(_, vid)| vid == video_id)
            .or_else(|| {
                self.last_active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == video_id)
            })
            .cloned();
        let Some(key) = target else {
            return;
        };
        if sec <= 0.05 {
            self.resume_sec.remove(&key);
        } else {
            self.resume_sec.insert(key, sec);
        }
    }

    /// 查询某条目内指定视频的下载态；空 `video_id` 回退键仅允许匹配该条目的首条有效视频，
    /// 绝不串污染同条目内的 v2/v3 等后续视频块。
    pub(crate) fn download_for(
        &self,
        item_id: &str,
        video_id: &str,
        is_first_video: bool,
    ) -> Option<&VideoDlUi> {
        self.downloads
            .get(&(item_id.to_string(), video_id.to_string()))
            .or_else(|| {
                is_first_video
                    .then(|| self.downloads.get(&(item_id.to_string(), String::new())))
                    .flatten()
            })
    }

    /// 查询某条目内指定视频的失败原因；空 `video_id` 回退键仅匹配首条有效视频。
    pub(crate) fn failure_for(
        &self,
        item_id: &str,
        video_id: &str,
        is_first_video: bool,
    ) -> Option<&str> {
        self.failures
            .get(&(item_id.to_string(), video_id.to_string()))
            .or_else(|| {
                is_first_video
                    .then(|| self.failures.get(&(item_id.to_string(), String::new())))
                    .flatten()
            })
            .map(String::as_str)
    }

    /// 发起下载前的去重判断：首条视频同时按 `(item_id, first_vid)` 与 `(item_id, "")` 去重。
    pub(crate) fn is_downloading_slot(
        &self,
        item_id: &str,
        video_id: Option<&str>,
        first_video_id: Option<&str>,
    ) -> bool {
        let vid = video_id.unwrap_or("");
        if self
            .downloads
            .contains_key(&(item_id.to_string(), vid.to_string()))
        {
            return true;
        }
        if vid.is_empty() {
            first_video_id.is_some_and(|first| {
                self.downloads
                    .contains_key(&(item_id.to_string(), first.to_string()))
            })
        } else if first_video_id == Some(vid) {
            self.downloads
                .contains_key(&(item_id.to_string(), String::new()))
        } else {
            false
        }
    }

    /// 按 `(item_id, video_id)` 取消指定槽位的在飞下载与挂起队列：
    /// 仅当 `is_first_video == true` 时才回退匹配 `(item_id, "")`，取消 v2 绝不误杀 v1。
    pub(crate) fn cancel_slot(
        &mut self,
        item_id: &ItemId,
        video_id: &str,
        is_first_video: bool,
    ) -> bool {
        let key = (item_id.clone(), video_id.to_string());
        let fallback = (item_id.clone(), String::new());
        let mut changed = false;
        if self.pending_download.as_ref() == Some(&key)
            || (is_first_video && self.pending_download.as_ref() == Some(&fallback))
        {
            self.pending_download = None;
            changed = true;
        }
        let target = if self.downloads.contains_key(&key) {
            Some(key)
        } else if is_first_video && self.downloads.contains_key(&fallback) {
            Some(fallback)
        } else {
            None
        };
        if let Some(k) = target
            && let Some(dl) = self.downloads.get_mut(&k)
        {
            dl.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            dl.cancelling = true;
            dl.auto_play = false;
            changed = true;
        }
        changed
    }

    /// 列表卡用：判断条目是否有任意一条视频正在下载。
    pub(crate) fn item_download(&self, item_id: &str) -> Option<(&str, &VideoDlUi)> {
        self.downloads
            .iter()
            .find(|((id, _), _)| id == item_id)
            .map(|((_, vid), dl)| (vid.as_str(), dl))
    }

    /// 列表卡用：判断条目是否有任意一条视频下载失败。
    pub(crate) fn item_failure(&self, item_id: &str) -> Option<(&str, &str)> {
        self.failures
            .iter()
            .find(|((id, _), _)| id == item_id)
            .map(|((_, vid), msg)| (vid.as_str(), msg.as_str()))
    }

    /// 删除 / 彻底删除命中了挂起、活跃或正在下载的条目时立即清掉并取消在飞下载，
    /// 彻底杜绝已删条目在后台下完后偷偷自动开播出声。
    pub(crate) fn clear_pending_if_in(&mut self, ids: &[ItemId]) {
        if self
            .pending_download
            .as_ref()
            .is_some_and(|(id, _)| ids.contains(id))
        {
            self.pending_download = None;
        }
        if self
            .active_video
            .as_ref()
            .is_some_and(|(id, _)| ids.contains(id))
        {
            self.deactivate_video();
        }
        self.orb.remove_items(ids, web_time::Instant::now());
        self.stopped.retain(|(id, _)| !ids.contains(id));
        self.completed.retain(|(id, _)| !ids.contains(id));
        for ((id, _), dl) in self.downloads.iter_mut() {
            if ids.contains(id) {
                dl.cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                dl.cancelling = true;
                dl.auto_play = false;
            }
        }
    }

    /// 清空回收站时终止命中的在飞下载与自动开播意图。
    pub(crate) fn cancel_downloads_where(&mut self, mut predicate: impl FnMut(&ItemId) -> bool) {
        if self
            .active_video
            .as_ref()
            .is_some_and(|(id, _)| predicate(id))
        {
            self.deactivate_video();
        }
        for ((id, _), dl) in self.downloads.iter_mut() {
            if predicate(id) {
                dl.cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                dl.cancelling = true;
                dl.auto_play = false;
            }
        }
    }

    /// 无差别清空挂起：清空回收站、取消引擎安装等「本次下载意图已作废」的场景。
    pub(crate) fn clear_pending(&mut self) {
        self.pending_download = None;
    }

    /// 引擎安装回调的续下裁决：安装成功且两类引擎都已就绪才取走挂起 `(item_id, video_id)`；
    /// 已下载完成时只清挂起、不重复下载；失败/缺引擎时保留挂起等下次。
    pub(crate) fn resume_after_engine_install(
        &mut self,
        install_ok: bool,
        engines_ready: bool,
        item_ready: bool,
    ) -> Option<VideoKey> {
        if !install_ok || !engines_ready {
            return None;
        }
        let key = self.pending_download.take()?;
        (!item_ready).then_some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::VideoState;

    #[test]
    fn pending_download_resumes_only_after_successful_engine_install() {
        let mut state = VideoState::default();
        state.pending_download = Some(("cap_video_1".to_string(), "v1".to_string()));

        assert_eq!(state.resume_after_engine_install(false, true, false), None);
        assert_eq!(state.resume_after_engine_install(true, false, false), None);
        assert!(state.pending_download.is_some());

        assert_eq!(
            state.resume_after_engine_install(true, true, false),
            Some(("cap_video_1".to_string(), "v1".to_string()))
        );
        assert_eq!(state.pending_download, None);
        assert_eq!(state.resume_after_engine_install(true, true, false), None);

        state.pending_download = Some(("cap_video_2".to_string(), "v0".to_string()));
        assert_eq!(state.resume_after_engine_install(true, true, true), None);
        assert_eq!(state.pending_download, None);

        state.pending_download = Some(("cap_video_3".to_string(), "v2".to_string()));
        state.reset_for_library();
        assert_eq!(state.resume_after_engine_install(true, true, false), None);
    }

    #[test]
    fn deleting_pending_or_active_item_clears_state() {
        let mut state = VideoState::default();
        state.pending_download = Some(("cap_video_pending".to_string(), "v1".to_string()));
        state.activate_video("cap_video_pending".to_string(), "v1".to_string());
        state.clear_pending_if_in(&["cap_other".to_string(), "cap_video_pending".to_string()]);
        assert_eq!(state.pending_download, None);
        assert_eq!(state.active_video, None);
    }

    #[test]
    fn deleting_unrelated_items_keeps_pending_download() {
        let mut state = VideoState::default();
        state.pending_download = Some(("cap_video_keep".to_string(), "v1".to_string()));
        state.clear_pending_if_in(&["cap_a".to_string(), "cap_b".to_string()]);
        assert_eq!(
            state.resume_after_engine_install(true, true, false),
            Some(("cap_video_keep".to_string(), "v1".to_string()))
        );
    }

    #[test]
    fn close_abort_is_reentrant_safe_and_permits_close_only_after_cleanup() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let mut state = VideoState::default();
        state.close_guard_open = true;
        let cancel = Arc::new(AtomicBool::new(false));
        state.downloads.insert(
            ("cap_video_1".to_string(), String::new()),
            crate::VideoDlUi {
                cancel: cancel.clone(),
                downloaded: 10,
                total: Some(100),
                speed_bps: None,
                phase: "download",
                cancelling: false,
                auto_play: true,
            },
        );

        let ids = state.begin_close_abort().expect("首次中断应进入清理态");
        assert_eq!(ids, vec!["cap_video_1".to_string()]);
        assert!(cancel.load(Ordering::Relaxed), "必须置取消旗标");
        assert!(state.close_guard_aborting);
        assert!(state.close_guard_open, "清理期间继续展示拦截弹窗");
        assert!(!state.allow_close_with_downloads, "清理完成前不得放行关窗");
        assert!(
            state.begin_close_abort().is_none(),
            "清理期间重复点击必须被防重入拦截"
        );

        state.finish_close_abort();
        assert!(!state.close_guard_aborting);
        assert!(!state.close_guard_open);
        assert!(state.allow_close_with_downloads);
    }

    #[test]
    fn active_video_singleton_caches_and_restores_resume_sec() {
        let mut state = VideoState::default();
        state.paint_gen = 10;
        state.activate_video("cap_1".into(), "v1".into());
        assert_eq!(state.active_video_resume_sec, None);
        state.record_progress("v1", 12.5);
        // 播放期 active_video_resume_sec 不被改动（防止触发 WebView 重载）。
        assert_eq!(state.active_video_resume_sec, None);
        state.deactivate_video();
        // 卸载后晚到的 pagehide 仍能更新进度。
        state.record_progress("v1", 13.2);
        state.activate_video("cap_1".into(), "v1".into());
        assert_eq!(state.active_video_resume_sec, Some(13.2));
        // 切到 v2：单例自动替换 v1。
        state.activate_video("cap_1".into(), "v2".into());
        assert_eq!(state.active_video, Some(("cap_1".into(), "v2".into())));
        assert_eq!(state.active_video_resume_sec, None);
    }
}
