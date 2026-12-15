//! Window presentation, animation, and loading state.

use crate::*;

pub(crate) struct PresentationState {
    pub(crate) last_frame: Instant,
    pub(crate) hover: HashMap<String, (f32, f32)>,
    pub(crate) thumb_fade: HashMap<ItemId, f32>,
    pub(crate) thumb_faded: HashSet<ItemId>,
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
    pub(crate) reader_seg_slide: SegSlide,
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
    }
}
