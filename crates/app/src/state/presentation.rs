//! Window presentation, animation, and loading state.

use crate::*;

const QUIET_CARD_FADE: Duration = Duration::from_millis(160);
const QUIET_FADE_TRACK_CAP: usize = 4096;

/// Quiet/外部库卡片淡入记账：只对首次可画的「业务键 + 路径版本」播放一次 160ms 淡入，
/// 已展示过（或同次淡入进行中）的热图复挂直接满 alpha。
#[derive(Default)]
pub(crate) struct QuietCardFadeTracker {
    started: HashMap<(String, PathBuf), Instant>,
    done: HashSet<(String, PathBuf)>,
    order: VecDeque<(String, PathBuf)>,
}

impl QuietCardFadeTracker {
    pub(crate) fn should_animate(
        &mut self,
        key: &str,
        path: Option<&std::path::Path>,
        drawable: bool,
        now: Instant,
    ) -> bool {
        if !drawable {
            return false;
        }
        let Some(path) = path else {
            return false;
        };
        let signature = (key.to_string(), path.to_path_buf());
        if self.done.contains(&signature) {
            return false;
        }
        if let Some(started_at) = self.started.get(&signature).copied() {
            if now.saturating_duration_since(started_at) < QUIET_CARD_FADE {
                return true;
            }
            self.started.remove(&signature);
            self.done.insert(signature.clone());
            self.order.push_back(signature);
            self.trim();
            return false;
        }
        self.started.insert(signature.clone(), now);
        self.order.push_back(signature);
        self.trim();
        true
    }

    pub(crate) fn clear(&mut self) {
        self.started.clear();
        self.done.clear();
        self.order.clear();
    }

    fn trim(&mut self) {
        while self.order.len() > QUIET_FADE_TRACK_CAP {
            if let Some(oldest) = self.order.pop_front() {
                self.started.remove(&oldest);
                self.done.remove(&oldest);
            }
        }
    }
}


/// Quiet/外部库卡片真实渲染计划：同键+路径版本淡入记账与主池只读就绪句柄查询一体。
pub(crate) struct QuietCardVisual {
    pub(crate) ready_image: Option<Arc<RenderImage>>,
    pub(crate) animate_fade: bool,
}

/// `quiet_card`/`render_quiet_list_row` 共用生产决策函数：只读主池，未就绪不淡入，
/// 首画（业务键+路径版本）播放一次 160ms，热图复挂直接满 alpha。
pub(crate) fn quiet_card_fade_plan(
    tracker: &mut QuietCardFadeTracker,
    business_key: &str,
    path: Option<&std::path::Path>,
    cache: &crate::image_cache::BudgetedImageCache,
    now: Instant,
) -> QuietCardVisual {
    let ready_image = path.and_then(|path| cache.ready_image(path));
    let animate_fade = tracker.should_animate(business_key, path, ready_image.is_some(), now);
    QuietCardVisual {
        ready_image,
        animate_fade,
    }
}

pub(crate) struct PresentationState {
    pub(crate) last_frame: Instant,
    pub(crate) hover: HashMap<String, (f32, f32)>,
    pub(crate) thumb_fade: HashMap<ItemId, f32>,
    pub(crate) thumb_faded: HashSet<ItemId>,
    /// 每张卡片最近一次真就绪并实际绘制的缩略图路径，用于同图旧位图过渡。
    pub(crate) thumb_displayed_path: HashMap<ItemId, PathBuf>,
    /// Quiet/外部库卡片淡入首次可画记账。
    pub(crate) quiet_card_fade: QuietCardFadeTracker,
    /// 刚从空间缓存同步恢复的列表 Rc 指针：恢复帧直接跳过首次 0→1 淡入，
    /// 列表 Rc 更新为新内容（指针变化）后自然恢复淡入，不影响真正新出现条目。
    pub(crate) restored_thumb_fade_ptr: Option<usize>,
    pub(crate) roll_total: RollingNumber,
    pub(crate) view_fade: Tween,
    /// 「剪藏 | 图像」分段共享滑块相位：0 = 剪藏，1 = 图像；切换空间时从当前位置重定向。
    pub(crate) space_slide: Tween,
    /// Quiet 仓库行悬停微动效：逐行补间（键 = 侧栏行 key，值 0..=1，180ms ease-out）。
    /// 只驱动图标上浮与品牌色叠层；行离开动画播完即回收。
    pub(crate) quiet_hover_tweens: HashMap<String, Tween>,
    /// 首次导入的仓库行入场：repo id + 0→1 进度；播完即清空，重开不再入场。
    pub(crate) quiet_enter: Option<(String, Tween)>,
    /// 仅 devtools：把微动效冻结在指定进度用于逐帧取证；正常运行为空。
    pub(crate) quiet_motion_hold: crate::motion::QuietMotionHold,
    /// 阅读器「纯净阅读 | 网页快照」分段共享滑块相位：0 = 纯净，1 = 快照。
    pub(crate) reader_seg_slide: Tween,
    /// 导出弹窗「Quiet | Obsidian」分段共享滑块相位：0 = Quiet，1 = Obsidian。
    pub(crate) export_target_slide: SegSlide,
    /// 筛选浮层排序维度分段共享滑块相位（段单位归一化 idx/(N-1)）。
    pub(crate) filter_sort_slide: SegSlide,
    /// 快照页最近报告的滚动百分比（0..1），切回纯净阅读时按它接力位置。
    pub(crate) snapshot_scroll_frac: f32,
    /// 设置弹窗与阅读器排版分段共享滑块相位（段单位：idx/(N-1)）：
    /// 主题外观（3 段）、默认打开空间（2 段）、行距（3 段）、版心宽度（3 段）、
    /// 正文字体（4 段）、网络代理模式（3 段）。
    pub(crate) settings_theme_slide: SegSlide,
    pub(crate) settings_space_slide: SegSlide,
    pub(crate) settings_lh_slide: SegSlide,
    pub(crate) settings_rw_slide: SegSlide,
    pub(crate) settings_font_slide: SegSlide,
    pub(crate) settings_proxy_slide: SegSlide,
    /// 017 防闪烁加载状态机（300ms 延时 / 500ms 最短展示）。
    pub(crate) loading: DelayedLoading,
    /// 014 卡片离场状态机（最多 3 张标准动画，超出快速淡出）。
    pub(crate) card_exit: CardExitTracker,
    /// 离场期间延后本地列表刷新，保证动画能看完；数据本身已立即提交。
    /// (到期时间, 是否清选区, 挂起时的视图代际)
    pub(crate) deferred_query: Option<(Instant, bool, u64)>,
    /// 视图上下文代际：切换空间/导航/筛选/搜索时递增，丢弃上一视图的迟到刷新。
    pub(crate) view_gen: u64,
    /// 最近一次列表查询失败原因（驱动空状态里的“重新加载”）。
    pub(crate) load_error: Option<String>,
}

impl PresentationState {
    /// Clear thumbnail animation history when switching libraries.
    pub(crate) fn reset_for_library(&mut self) {
        self.thumb_fade.clear();
        self.thumb_faded.clear();
        self.thumb_displayed_path.clear();
        self.quiet_card_fade.clear();
        self.restored_thumb_fade_ptr = None;
    }

    /// 标记录恢复帧对应的列表 Rc；在 `card_fade` 中跳过 0→1 淡入。
    pub(crate) fn mark_restored_list(&mut self, items: &Rc<Vec<crate::api::ItemSummary>>) {
        self.restored_thumb_fade_ptr = Some(Rc::as_ptr(items) as *const () as usize);
    }

    /// 当前列表是否正是刚从空间缓存恢复的列表。
    pub(crate) fn is_restored_list(&self, items: &Rc<Vec<crate::api::ItemSummary>>) -> bool {
        self.restored_thumb_fade_ptr == Some(Rc::as_ptr(items) as *const () as usize)
    }

    /// 卡片封面透明度计算（唯一真相源）：已淡入过、缩略图已命中缓存或列表刚从空间
    /// 快照恢复时直接满不透明；只有真正新出现且尚无缩略图的条目才从 0→1 淡入。
    pub(crate) fn card_fade(&mut self, id: &str, thumb_ready: bool, restored: bool) -> f32 {
        if self.thumb_faded.contains(id) || thumb_ready || restored {
            self.thumb_fade.remove(id);
            self.thumb_faded.insert(id.to_string());
            return 1.0;
        }
        *self.thumb_fade.entry(id.to_string()).or_insert(0.0)
    }

    /// 切空间：分段滑块从当前相位接力到新目标；内容区不重播整块 0→1 淡入，
    /// `view_fade` 保持当前相位，避免网格首帧从透明重新淡入造成闪烁。
    pub(crate) fn on_space_switch(&mut self, next: AppSpace, reduce_motion: bool, now: Instant) {
        let slide_target = if next == AppSpace::Clips { 0.0 } else { 1.0 };
        self.space_slide.switch_to(slide_target, reduce_motion, now);
        self.settings_space_slide.set(slide_target, reduce_motion, now);
    }
}

#[cfg(test)]
mod tests {
    use super::{PresentationState, QuietCardFadeTracker};
    use crate::AppSpace;
    use std::collections::{HashMap, HashSet};
    use std::time::Duration;
    use web_time::Instant;

    fn presentation_for_test() -> PresentationState {
        PresentationState {
            last_frame: Instant::now(),
            hover: HashMap::new(),
            thumb_fade: HashMap::new(),
            thumb_faded: HashSet::new(),
            thumb_displayed_path: HashMap::new(),
            quiet_card_fade: QuietCardFadeTracker::default(),
            restored_thumb_fade_ptr: None,
            roll_total: crate::motion::RollingNumber::new(0),
            view_fade: crate::motion::Tween::new(1.0),
            space_slide: crate::motion::Tween::new(0.0),
            quiet_hover_tweens: HashMap::new(),
            quiet_enter: None,
            quiet_motion_hold: crate::motion::QuietMotionHold::default(),
            reader_seg_slide: crate::motion::Tween::new(0.0),
            export_target_slide: crate::motion::SegSlide::new(0.0),
            filter_sort_slide: crate::motion::SegSlide::new(0.0),
            snapshot_scroll_frac: 0.0,
            settings_theme_slide: crate::motion::SegSlide::new(0.0),
            settings_space_slide: crate::motion::SegSlide::new(0.0),
            settings_lh_slide: crate::motion::SegSlide::new(0.0),
            settings_rw_slide: crate::motion::SegSlide::new(0.0),
            settings_font_slide: crate::motion::SegSlide::new(0.0),
            settings_proxy_slide: crate::motion::SegSlide::new(0.0),
            loading: crate::ui::skeleton::DelayedLoading::new(),
            card_exit: crate::ui::card_exit::CardExitTracker::new(),
            deferred_query: None,
            view_gen: 0,
            load_error: None,
        }
    }

    #[::core::prelude::v1::test]
    fn restored_list_and_cached_thumbnails_skip_card_fade_but_new_items_keep_it() {
        let mut presentation = presentation_for_test();
        // 恢复列表：即使缩略图未命中缓存也跳过 0→1 淡入。
        assert_eq!(presentation.card_fade("restored", false, true), 1.0);
        assert!(presentation.thumb_faded.contains("restored"));
        assert!(!presentation.thumb_fade.contains_key("restored"));
        // 已淡入条目在后续帧保持不透明。
        assert_eq!(presentation.card_fade("restored", false, false), 1.0);
        // 已命中缓存缩略图：立即不透明。
        assert_eq!(presentation.card_fade("cached", true, false), 1.0);
        assert!(presentation.thumb_faded.contains("cached"));
        // 真正新出现且无缩略图：仍从 0 开始淡入。
        assert_eq!(presentation.card_fade("brand-new", false, false), 0.0);
        assert!(presentation.thumb_fade.contains_key("brand-new"));
        assert!(!presentation.thumb_faded.contains("brand-new"));
        // 换库重置后不再跳过。
        presentation.reset_for_library();
        assert!(!presentation.thumb_faded.contains("restored"));
        assert_eq!(presentation.card_fade("after-reset", false, false), 0.0);
    }

    #[::core::prelude::v1::test]
    fn space_switch_keeps_content_view_fade_without_restarting() {
        let mut presentation = presentation_for_test();
        let now = Instant::now();
        // 内容淡入已完成：切空间后必须保持 opacity 1，绝不从 0 重播整块淡入。
        assert!((presentation.view_fade.value(now) - 1.0).abs() < f32::EPSILON);
        presentation.on_space_switch(AppSpace::Gallery, false, now);
        presentation.on_space_switch(AppSpace::Clips, false, now + Duration::from_millis(16));
        assert!(
            (presentation.view_fade.value(now + Duration::from_millis(16)) - 1.0).abs()
                < f32::EPSILON,
            "切空间不得把内容 view_fade 重置为 0"
        );
        // 减少动效：分段滑块仍直接落到目标相位，不启动补间。
        presentation.on_space_switch(AppSpace::Gallery, true, now + Duration::from_millis(32));
        assert!((presentation.space_slide.value(now + Duration::from_millis(32)) - 1.0).abs() < 0.001);
    }
}
