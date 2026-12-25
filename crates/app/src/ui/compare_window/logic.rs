//! 独立单图对照窗的纯逻辑：初始尺寸、落点定位、拖出窗外判定、打开去重与切库清理。
//!
//! 不依赖窗口句柄或渲染上下文，便于单元测试锁定边界。

use std::path::Path;

use crate::api::ItemId;

/// 对照窗初始尺寸范围（贴合图片宽高比，同时保证可读的最小画布与不遮挡主界面的最大尺寸）。
pub(crate) const COMPARE_MIN_W: f32 = 480.0;
pub(crate) const COMPARE_MIN_H: f32 = 360.0;
pub(crate) const COMPARE_MAX_W: f32 = 960.0;
pub(crate) const COMPARE_MAX_H: f32 = 760.0;
/// 对照窗拖拽缩放时的硬下限（用户可以继续缩小，但不至于缩成一条缝）。
pub(crate) const COMPARE_WINDOW_MIN_W: f32 = 360.0;
pub(crate) const COMPARE_WINDOW_MIN_H: f32 = 280.0;
/// 无尺寸信息（示范占位图 / 解析失败）时的回退窗口尺寸。
pub(crate) const COMPARE_FALLBACK_SIZE: (f32, f32) = (720.0, 540.0);
/// 对照窗四周悬浮元素（右上胶囊 / 已置顶蓝点 / 左下缩放角标）距窗口边缘的统一内缩。
pub(crate) const COMPARE_OVERLAY_INSET: f32 = 10.0;
/// 右上角微浮胶囊内边距与按钮间距。
pub(crate) const COMPARE_CAPSULE_PAD: f32 = 3.0;
pub(crate) const COMPARE_CAPSULE_GAP: f32 = 2.0;
/// 胶囊内按钮高度、文字按钮左右内边距与竖分隔线高度。
pub(crate) const COMPARE_CAPSULE_BTN_H: f32 = 26.0;
pub(crate) const COMPARE_CAPSULE_BTN_PAD_X: f32 = 7.0;
pub(crate) const COMPARE_SEPARATOR_H: f32 = 12.0;
/// 胶囊总高 = 按钮高 + 上下内边距 + 上下各 1px 描边（26 + 3×2 + 2）。
pub(crate) const COMPARE_CAPSULE_H: f32 =
    COMPARE_CAPSULE_BTN_H + COMPARE_CAPSULE_PAD * 2.0 + 2.0;
/// 已置顶提示蓝点直径（平时态唯一轻量提示）。
pub(crate) const COMPARE_PIN_DOT_SIZE: f32 = 8.0;
/// 顶部透明拖拽热区高度：去掉通栏顶条后仍可按住窗口顶部自由拖动。
pub(crate) const COMPARE_DRAG_STRIP_H: f32 = 32.0;

/// 悬停控件（右上胶囊 + 左下缩放角标）的淡入淡出目标值：
/// 只要指针在窗口内任意位置即显现，移出窗口淡出。
pub(crate) const fn compare_controls_target(window_hovered: bool) -> f32 {
    if window_hovered {
        1.0
    } else {
        0.0
    }
}

/// 已置顶提示蓝点的不透明度：胶囊隐藏时以 0.92 显露，胶囊浮现时随其淡出让位。
pub(crate) fn compare_pin_dot_opacity(pinned: bool, controls_alpha: f32) -> f32 {
    if pinned {
        (1.0 - controls_alpha.clamp(0.0, 1.0)) * 0.92
    } else {
        0.0
    }
}

/// 屏幕可用区（逻辑像素，全局坐标）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CompareScreen {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl CompareScreen {
    pub(crate) fn contains(&self, point: (f32, f32)) -> bool {
        point.0 >= self.x
            && point.0 <= self.x + self.w
            && point.1 >= self.y
            && point.1 <= self.y + self.h
    }
}

/// 对照窗初始尺寸：贴合图片真实宽高比，并限制在 `480×360 ～ 960×760` 之间。
///
/// - 小图不放大到糊：优先保持 1:1，低于最小尺寸时才等比放大；
/// - 大图等比缩到能完整放进上限框；
/// - 极端长宽比（如超长截图）在无法同时满足上下限时优先守住最大边，再钳制另一边。
pub(crate) fn compare_window_size(dims: Option<(u32, u32)>) -> (f32, f32) {
    let Some((w, h)) = dims
        .map(|(w, h)| (w as f32, h as f32))
        .filter(|(w, h)| *w >= 1.0 && *h >= 1.0)
    else {
        return COMPARE_FALLBACK_SIZE;
    };
    let fit_max = (COMPARE_MAX_W / w).min(COMPARE_MAX_H / h);
    let min_scale = (COMPARE_MIN_W / w).max(COMPARE_MIN_H / h);
    let preferred = fit_max.min(1.0).max(min_scale);
    let scale = preferred.min(fit_max);
    let width = (w * scale).clamp(COMPARE_MIN_W, COMPARE_MAX_W);
    let height = (h * scale).clamp(COMPARE_MIN_H, COMPARE_MAX_H);
    (width.round(), height.round())
}

/// 指针是否已越出主窗口视口（逻辑坐标，允许贴边）。
pub(crate) fn pointer_outside_viewport(pos: (f32, f32), viewport: (f32, f32)) -> bool {
    pos.0 < 0.0 || pos.1 < 0.0 || pos.0 > viewport.0 || pos.1 > viewport.1
}

/// 拖拽松手时是否打开独立对照窗。
///
/// 只有「越出主窗口 + 未命中内部投递目标 + 拖拽对象是单张图片」三条同时成立才打开；
/// 窗内松手一律交回原有侧栏归类拖拽，互不干扰。
pub(crate) fn drag_release_opens_compare(
    release_outside: bool,
    hit_internal_drop: bool,
    single_image: bool,
) -> bool {
    release_outside && !hit_internal_drop && single_image
}

/// 新开对照窗在指定屏幕上的左上角落点：以松手点/主窗中心为中心，完整收进该屏可用区。
///
/// 返回 `(x, y, Some(screen_id))`；没有屏幕信息时回退到屏幕原点。
pub(crate) fn place_compare_window(
    anchor: (f32, f32),
    size: (f32, f32),
    screens: &[CompareScreen],
) -> (f32, f32, Option<u64>) {
    let Some(screen) = screens
        .iter()
        .find(|s| s.contains(anchor))
        .or_else(|| screens.first())
    else {
        return ((anchor.0 - size.0 * 0.5).max(0.0), (anchor.1 - size.1 * 0.5).max(0.0), None);
    };
    let margin = 12.0;
    let max_x = (screen.x + screen.w - size.0 - margin).max(screen.x + margin);
    let max_y = (screen.y + screen.h - size.1 - margin).max(screen.y + margin);
    let x = (anchor.0 - size.0 * 0.5).clamp(screen.x + margin, max_x);
    let y = (anchor.1 - size.1 * 0.5).clamp(screen.y + margin, max_y);
    (x.round(), y.round(), Some(screen.id))
}

/// 置顶开关翻转。
pub(crate) const fn compare_pin_toggled(pinned: bool) -> bool {
    !pinned
}

/// 主图库条目对照窗去重键。
pub(crate) fn compare_gallery_key(id: &str) -> String {
    format!("item:{id}")
}

/// 外部仓库/本机文件对照窗去重键（按绝对路径归一，Windows 大小写不敏感由调用方先规范化）。
pub(crate) fn compare_quiet_key(path: &Path) -> String {
    format!("file:{}", path.to_string_lossy().replace('\\', "/"))
}

/// Apple 照片对照窗去重键：按稳定 localIdentifier 去重，不同虚拟路径写法落到同一窗口。
pub(crate) fn compare_apple_key(local_id: &str) -> String {
    format!("apple:{local_id}")
}

/// 打开对照窗的去重判定结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareOpenDecision {
    /// 尚无同图窗口：创建新窗口。
    OpenNew,
    /// 同图窗口已在屏幕：置前激活，不再堆叠。
    FocusExisting,
    /// 同图窗口正在异步创建：忽略本次请求，等创建完成。
    AlreadyOpening,
}

/// 对照窗开合追踪（不含窗口句柄，纯状态机）：
/// - 按 `key` 去重：重复打开同一张图只置前，不无限堆叠；
/// - 切库时 `clear_for_library_switch` 递增世代号，晚到的异步创建结果会因世代不匹配被拒绝并关闭。
#[derive(Debug, Default)]
pub(crate) struct CompareOpenTracker {
    keys: Vec<String>,
    pending: Vec<String>,
    generation: u64,
}

impl CompareOpenTracker {
    /// 只读探测：该图是否已打开 / 正在打开（不占位、不改变状态）。
    pub(crate) fn decision(&self, key: &str) -> CompareOpenDecision {
        if self.keys.iter().any(|k| k == key) {
            return CompareOpenDecision::FocusExisting;
        }
        if self.pending.iter().any(|k| k == key) {
            return CompareOpenDecision::AlreadyOpening;
        }
        CompareOpenDecision::OpenNew
    }

    pub(crate) fn begin(&mut self, key: &str) -> CompareOpenDecision {
        let decision = self.decision(key);
        if decision == CompareOpenDecision::OpenNew {
            self.pending.push(key.to_string());
        }
        decision
    }

    /// 异步创建完成：仅在仍属同一世代且仍在 pending 中时登记成功。
    pub(crate) fn finish(&mut self, key: &str, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        let Some(pos) = self.pending.iter().position(|k| k == key) else {
            return false;
        };
        self.pending.remove(pos);
        if !self.keys.iter().any(|k| k == key) {
            self.keys.push(key.to_string());
        }
        true
    }

    /// 异步创建失败或窗口已被用户关闭：释放去重键，允许再次打开。
    pub(crate) fn release(&mut self, key: &str) {
        self.keys.retain(|k| k != key);
        self.pending.retain(|k| k != key);
    }

    /// 当前仍存活的对照窗键（只读快照，供状态输出与测试）。
    pub(crate) fn keys(&self) -> &[String] {
        &self.keys
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// 切换资料库 / 关闭主窗口：清空全部键并推进世代，阻止晚到的旧库窗口落地。
    pub(crate) fn clear_for_library_switch(&mut self) -> u64 {
        self.keys.clear();
        self.pending.clear();
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }
}

/// 拖拽载荷：图库条目集合或外部仓库图片集合。
#[derive(Clone, Debug)]
pub(crate) enum DragOutPayload {
    Library(Vec<ItemId>),
    Quiet(Vec<crate::QuietDragItem>),
}

/// 主窗口拖动图片时的拖出窗外状态（GPUI 内部拖拽体系：网格/行/外部仓库卡片）。
#[derive(Clone, Debug)]
pub(crate) struct DragOutState {
    pub payload: DragOutPayload,
    /// 拖拽对象可打开独立窗口（单张图片对照窗 / 单篇剪藏独立阅读窗）。
    pub eligible: bool,
    /// 本次拖出目标是剪藏独立阅读窗（而非单图对照窗）。
    pub clip_popout: bool,
    pub outside: bool,
    pub local: (f32, f32),
}

/// 详情预览页从图片本体拖出窗外的状态（复用查看器窗口级鼠标事件）。
#[derive(Clone, Debug)]
pub(crate) struct PreviewDragOutState {
    pub source: crate::PreviewSource,
    pub index: usize,
    pub size: (f32, f32),
    pub grab: (f32, f32),
    pub outside: bool,
    pub local: (f32, f32),
}
