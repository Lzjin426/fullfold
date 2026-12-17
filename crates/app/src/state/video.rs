//! Video download, playback, and engine state owned by the main window.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use std::path::PathBuf;

use crate::platform::webview::{ScrollViewportProbe, VideoViewportProbe};
use crate::{VideoDlUi, VideoEngineInstallUi, api::ItemId, bg};

/// 内嵌播放失败信息：区分在线加载失败与本地宿主故障，供原位卡片给出对应动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlinePlayError {
    pub message: String,
    /// 是否来自在线播放（重试应重新走在线播放，绝不变成下载）。
    pub online: bool,
}

/// 条目内单条视频的唯一键：`(item_id, video_id)`。
/// 列表卡/菜单未指定具体槽位时 `video_id` 为空串（代表条目的首条视频）。
pub(crate) type VideoKey = (ItemId, String);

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
    pub proxy_testing: bool,
    /// 代理「测试连接」结果（中文人话）。
    pub proxy_result: Option<std::result::Result<String, String>>,
    /// 点了「下载视频」却缺引擎的待下载 `(item_id, video_id)`：组件装好后自动续下。
    pub pending_download: Option<VideoKey>,
    /// 全软件单例活跃播放视频；切换条目/空间/快照或点另一个视频时自动卸载旧实例。
    pub active_video: Option<VideoKey>,
    /// 每次激活递增的播放尝试编号：把播放页回调整体绑定到本次播放，迟到回调一律丢弃。
    pub active_video_attempt: u64,
    /// 当前活跃播放是否处于暂停态（下载完成转本地时保留暂停/播放状态，避免重播或误播）。
    pub active_video_paused: bool,
    /// 激活时固化的续播秒数（播放期不再改动，避免 `timeupdate` 触发 WebView 重载）。
    pub active_video_resume_sec: Option<f64>,
    /// 激活当帧的 `paint_gen`，用于区分「尚未首帧绘制」与「已滚出虚拟列表」。
    pub active_video_activated_gen: u64,
    /// 激活后若视频块仅部分露出可视区，首帧自动滚动进视口一次（避免点击后立刻被越界守卫卸载）。
    pub active_video_autoscroll_pending: bool,
    /// 内嵌播放启动前/启动期的错误提示（如本地文件失联或原生播放器初始化失败），供原位卡片展示兜底入口。
    pub inline_play_error: Option<(VideoKey, InlinePlayError)>,
    /// 最近一次活跃视频键（接收卸载瞬间晚到的 `pagehide` 进度回传）。
    pub last_active_video: Option<VideoKey>,
    /// 每条视频的内存态续播进度（秒），滚出卸载后再次点击直接续播。
    pub resume_sec: HashMap<VideoKey, f64>,
    /// 主窗口每帧递增的渲染帧号，配对 canvas 探针判定视频块本帧是否可见。
    pub paint_gen: u64,
    /// 当前活跃原位视频块的最新几何探针。
    pub video_rect_probe: Rc<Cell<VideoViewportProbe>>,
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
            proxy_testing: false,
            proxy_result: None,
            pending_download: None,
            active_video: None,
            active_video_attempt: 0,
            active_video_paused: false,
            active_video_resume_sec: None,
            active_video_activated_gen: 0,
            active_video_autoscroll_pending: false,
            inline_play_error: None,
            last_active_video: None,
            resume_sec: HashMap::new(),
            paint_gen: 0,
            video_rect_probe: Rc::new(Cell::new(VideoViewportProbe::default())),
            scroll_rect_probe: Rc::new(Cell::new(ScrollViewportProbe::default())),
            orb: crate::ui::video::DownloadOrbState::default(),
            close_guard_open: false,
            close_guard_count: 0,
            allow_close_with_downloads: false,
            close_guard_aborting: false,
            lightbox: None,
            probed_dims: HashMap::new(),
            pending_jump_play: None,
            standalone: None,
            standalone_resume: HashMap::new(),
        }
    }
}

impl VideoState {
    pub(crate) fn reset_for_library(&mut self) {
        // 切库后旧条目 ID 失去意义，挂起与活跃播放必须一起清空。
        self.clear_pending();
        self.deactivate_video();
        self.active_video_attempt = 0;
        self.last_active_video = None;
        self.resume_sec.clear();
        self.downloads.clear();
        self.failures.clear();
        self.orb.clear();
        self.close_guard_open = false;
        self.close_guard_count = 0;
        self.allow_close_with_downloads = false;
        self.close_guard_aborting = false;
        self.lightbox = None;
        self.probed_dims.clear();
        self.pending_jump_play = None;
        self.standalone = None;
        self.standalone_resume.clear();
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
        self.close_guard_aborting = true;
        Some(ids)
    }

    /// 后台清理完成后放行关窗：退出清理态并解除关窗拦截。
    pub(crate) fn finish_close_abort(&mut self) {
        self.close_guard_aborting = false;
        self.close_guard_open = false;
        self.allow_close_with_downloads = true;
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
        // 灯箱放大/缩回同一活跃视频不算新的播放尝试（不强制重载页面，保留无缝播放）；
        // 卸载后重新点播或失败重试时 active_video 为空，必然推进尝试编号。
        if self.active_video.as_ref() != Some(&key) {
            self.active_video_attempt = self.active_video_attempt.wrapping_add(1);
            self.active_video_paused = false;
        }
        self.active_video = Some(key.clone());
        self.last_active_video = Some(key);
        self.active_video_resume_sec = resume;
        self.active_video_activated_gen = self.paint_gen;
        self.active_video_autoscroll_pending = true;
        self.inline_play_error = None;
        self.video_rect_probe.set(VideoViewportProbe::default());
    }

    /// 卸载当前活跃视频退回高清封面（保留 `resume_sec` 供下次续播）。
    pub(crate) fn deactivate_video(&mut self) {
        self.active_video = None;
        self.active_video_paused = false;
        self.active_video_resume_sec = None;
        self.active_video_autoscroll_pending = false;
        self.inline_play_error = None;
        self.video_rect_probe.set(VideoViewportProbe::default());
    }

    /// 记录原位内嵌播放失败原因（同时卸载活跃槽位，保留错误卡片供用户点「用系统播放器打开」）。
    pub(crate) fn set_inline_play_error(&mut self, item_id: ItemId, video_id: String, reason: String) {
        self.set_inline_play_error_with_origin(item_id, video_id, reason, false);
    }

    /// 记录在线播放失败（重试重新走在线播放，不触发下载、不写本地就绪）。
    pub(crate) fn set_inline_play_error_online(
        &mut self,
        item_id: ItemId,
        video_id: String,
        reason: String,
    ) {
        self.set_inline_play_error_with_origin(item_id, video_id, reason, true);
    }

    fn set_inline_play_error_with_origin(
        &mut self,
        item_id: ItemId,
        video_id: String,
        reason: String,
        online: bool,
    ) {
        self.deactivate_video();
        self.inline_play_error = Some((
            (item_id, video_id),
            InlinePlayError {
                message: reason,
                online,
            },
        ));
    }

    /// 查询指定视频块的内嵌播放错误原因。
    pub(crate) fn inline_play_error_for(&self, item_id: &str, video_id: &str) -> Option<&InlinePlayError> {
        self.inline_play_error
            .as_ref()
            .filter(|((aid, avid), _)| aid == item_id && avid == video_id)
            .map(|(_, error)| error)
    }

    /// 清除指定视频块的内嵌播放错误提示。
    pub(crate) fn clear_inline_play_error(&mut self) {
        self.inline_play_error = None;
    }

    /// 只清除匹配 `(item_id, video_id)` 的旧在线错误，绝不误清其它条目/视频。
    pub(crate) fn clear_inline_play_error_for(&mut self, item_id: &str, video_id: &str) {
        if self
            .inline_play_error
            .as_ref()
            .is_some_and(|((aid, avid), _)| aid == item_id && avid == video_id)
        {
            self.inline_play_error = None;
        }
    }

    /// 清理与指定视频匹配的灯箱标记（在线播放失败时让错误卡片回到正文原位）。
    pub(crate) fn clear_lightbox_for(&mut self, item_id: &str, video_id: &str) {
        if self
            .lightbox
            .as_ref()
            .is_some_and(|(lid, lvid)| lid == item_id && lvid == video_id)
        {
            self.lightbox = None;
        }
    }

    /// 关闭灯箱护栏：该视频存在未清除的内嵌错误时只退出灯箱并保留错误，
    /// 返回 `true` 表示调用方不得恢复活跃播放（避免关闭失败灯箱隐式重试远程拉流）。
    pub(crate) fn dismiss_failed_lightbox(&mut self, item_id: &str, video_id: &str) -> bool {
        if self.inline_play_error_for(item_id, video_id).is_none() {
            return false;
        }
        self.clear_lightbox_for(item_id, video_id);
        true
    }

    /// 重载/转本地时是否自动开播：保留暂停态（暂停中的在线视频切本地不自动续播）。
    pub(crate) fn active_should_autoplay(&self) -> bool {
        !self.active_video_paused
    }

    /// 记录当前活跃播放的暂停状态（仅当前活跃视频有效，迟到/其它视频事件忽略）。
    pub(crate) fn record_playback_state(&mut self, video_id: &str, paused: bool) {
        if self
            .active_video
            .as_ref()
            .is_some_and(|(_, vid)| vid == video_id)
        {
            self.active_video_paused = paused;
        }
    }

    /// 下载成功后：清除匹配条目的旧在线错误；若该条目正活跃，刷新最新续播点并保留暂停态，
    /// 使在线转本地重载时从当前位置继续，不重播、不双声、不串到其它视频。
    pub(crate) fn on_local_video_ready(&mut self, item_id: &str, video_id: &str) {
        self.clear_inline_play_error_for(item_id, video_id);
        let active_key = (item_id.to_string(), video_id.to_string());
        if self.active_video.as_ref() == Some(&active_key) {
            self.active_video_resume_sec = self
                .resume_sec
                .get(&active_key)
                .copied()
                .filter(|sec| *sec > 0.05);
        }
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
