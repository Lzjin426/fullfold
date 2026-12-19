//! 026 · 浮层空间不足时自动避让。
//!
//! 纯几何模块：菜单、提示、划词浮条和对话框共用同一套规则。
//! - 视窗四边保留 16px 安全边距，触发元素与浮层间距 8px；
//! - 首选方向放不下时向反方向翻转（下→上、右→左）；
//! - 翻转后仍贴边时，沿另一轴回拉进安全区；
//! - 浮层比可用高度还高时返回 `max_height`，由容器内部滚动，绝不被窗口裁切。
//!
//! 这里不依赖 GPUI，所有坐标都是逻辑像素；渲染层只负责把结果写进
//! `left/top/max_h`。单测覆盖翻转、回拉、超高限高与四边安全距。

/// 视窗四边安全边距。
pub const SAFE_MARGIN: f32 = 16.0;
/// 浮层与触发元素之间的间距。
pub const TRIGGER_GAP: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// 以某点为锚（宽高为 0），用于跟随光标的提示与划词浮条。
    pub const fn point(x: f32, y: f32) -> Self {
        Self { x, y, w: 0.0, h: 0.0 }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn inset(self, margin: f32) -> Self {
        Self {
            x: self.x + margin,
            y: self.y + margin,
            w: (self.w - margin * 2.0).max(0.0),
            h: (self.h - margin * 2.0).max(0.0),
        }
    }

    /// 中心点。
    pub fn center(self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    fn is_vertical(self) -> bool {
        matches!(self, Side::Top | Side::Bottom)
    }
}

/// 定位结果。`max_height` 为 `Some` 时渲染层必须对浮层限高并允许内部滚动。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub side: Side,
    pub flipped: bool,
    pub max_height: Option<f32>,
}

fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < lo { lo } else { v.clamp(lo, hi) }
}

/// 沿首选方向定位一个浮层。
///
/// `anchor` 是触发元素矩形；`size` 是浮层期望尺寸（高度可被 `max_height` 限制）；
/// `view` 是窗口/可用区域；`preferred` 是首选方向。
pub fn place(anchor: Rect, size: (f32, f32), view: Rect, preferred: Side) -> Placed {
    let safe = view.inset(SAFE_MARGIN);
    let (w, h) = (size.0.max(0.0), size.1.max(0.0));
    let gap = TRIGGER_GAP;

    let fits = |side: Side| -> bool {
        match side {
            Side::Bottom => anchor.bottom() + gap + h <= safe.bottom() + 0.01,
            Side::Top => anchor.y - gap - h >= safe.y - 0.01,
            Side::Right => anchor.right() + gap + w <= safe.right() + 0.01,
            Side::Left => anchor.x - gap - w >= safe.x - 0.01,
        }
    };

    let mut side = preferred;
    let mut flipped = false;
    if !fits(preferred) && fits(preferred.opposite()) {
        side = preferred.opposite();
        flipped = true;
    }

    let max_height = (h > safe.h + 0.01).then_some(safe.h);
    let mut x;
    let mut y;

    if side.is_vertical() {
        x = clamp(anchor.center().0 - w * 0.5, safe.x, safe.right() - w);
        let natural_y = match side {
            Side::Bottom => anchor.bottom() + gap,
            Side::Top => anchor.y - gap - h,
            _ => unreachable!(),
        };
        // 若首选方向仍放不下（两侧都空间不足），先回拉到安全区，再限高滚动。
        y = clamp(natural_y, safe.y, safe.bottom() - h);
        if h > safe.h {
            y = safe.y;
        }
    } else {
        y = clamp(anchor.center().1 - h * 0.5, safe.y, safe.bottom() - h);
        let natural_x = match side {
            Side::Right => anchor.right() + gap,
            Side::Left => anchor.x - gap - w,
            _ => unreachable!(),
        };
        x = clamp(natural_x, safe.x, safe.right() - w);
    }

    // 浮层比可用宽度还宽时同样回拉，并让渲染层按安全宽度收缩。
    if w > safe.w {
        x = safe.x;
    }

    Placed {
        x,
        y,
        side,
        flipped,
        max_height,
    }
}

/// 以点（光标 / 选区锚点）定位，常用于提示与划词浮条。
pub fn place_point(point: (f32, f32), size: (f32, f32), view: Rect, preferred: Side) -> Placed {
    place(Rect::point(point.0, point.1), size, view, preferred)
}

/// 阅读区在三栏布局中的实际可用宽度（扣除侧栏、剪藏列表与检查器）。
/// 不做 360 下限抬高：1040 窗并开信息栏时真实阅读面板可窄至约 283px，
/// 浮层/折叠标记必须按真实面板宽夹紧，不能越界压到信息栏。
pub fn pane_width(viewport_w: f32, sidebar: f32, feed: f32, inspector: f32) -> f32 {
    (viewport_w - sidebar - feed - inspector).max(0.0)
}

/// 浮层从 `y` 到视窗底部安全线的可用高度。
pub fn height_from(view: Rect, y: f32) -> f32 {
    (view.inset(SAFE_MARGIN).bottom() - y).max(0.0)
}

/// 没有触发元素、只有一个期望位置时（右键菜单）：直接夹紧进安全区。
pub fn clamp_into(desired: (f32, f32), size: (f32, f32), view: Rect) -> Placed {
    let safe = view.inset(SAFE_MARGIN);
    let (w, h) = (size.0.max(0.0), size.1.max(0.0));
    let max_height = (h > safe.h + 0.01).then_some(safe.h);
    let x = clamp(desired.0, safe.x, safe.right() - w.min(safe.w));
    let y = if h > safe.h {
        safe.y
    } else {
        clamp(desired.1, safe.y, safe.bottom() - h)
    };
    Placed {
        x,
        y,
        side: Side::Bottom,
        flipped: false,
        max_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: Rect = Rect::new(0.0, 0.0, 1280.0, 800.0);

    #[test]
    fn bottom_preferred_fits() {
        let anchor = Rect::new(100.0, 100.0, 40.0, 30.0);
        let p = place(anchor, (240.0, 300.0), VIEW, Side::Bottom);
        assert_eq!(p.y, 138.0, "触发间距 8px");
        assert_eq!(p.x, 16.0, "水平居中后回拉进 16px 安全区");
        assert!(!p.flipped);
        assert_eq!(p.max_height, None);
    }

    #[test]
    fn bottom_flips_to_top_near_bottom_edge() {
        let anchor = Rect::new(500.0, 700.0, 40.0, 24.0);
        let p = place(anchor, (240.0, 300.0), VIEW, Side::Bottom);
        assert!(p.flipped);
        assert_eq!(p.side, Side::Top);
        assert_eq!(p.y, 700.0 - 8.0 - 300.0);
        assert!(p.y >= 16.0);
    }

    #[test]
    fn top_flips_to_bottom_near_top_edge() {
        let anchor = Rect::new(500.0, 20.0, 40.0, 24.0);
        let p = place(anchor, (240.0, 200.0), VIEW, Side::Top);
        assert!(p.flipped);
        assert_eq!(p.side, Side::Bottom);
        assert_eq!(p.y, 20.0 + 24.0 + 8.0);
    }

    #[test]
    fn right_flips_left_at_right_edge() {
        let anchor = Rect::new(1200.0, 300.0, 40.0, 30.0);
        let p = place(anchor, (240.0, 180.0), VIEW, Side::Right);
        assert!(p.flipped);
        assert_eq!(p.side, Side::Left);
        assert_eq!(p.x, 1200.0 - 8.0 - 240.0);
        assert!(p.y >= 16.0 && p.y + 180.0 <= 784.0);
    }

    #[test]
    fn left_flips_right_at_left_edge() {
        let anchor = Rect::new(10.0, 300.0, 40.0, 30.0);
        let p = place(anchor, (240.0, 180.0), VIEW, Side::Left);
        assert!(p.flipped);
        assert_eq!(p.side, Side::Right);
        assert_eq!(p.x, 10.0 + 40.0 + 8.0);
    }

    #[test]
    fn oversized_menu_gets_max_height_and_starts_at_safe_top() {
        let anchor = Rect::new(100.0, 400.0, 40.0, 30.0);
        let p = place(anchor, (240.0, 1000.0), VIEW, Side::Bottom);
        assert_eq!(p.max_height, Some(768.0));
        assert_eq!(p.y, 16.0);
    }

    #[test]
    fn all_four_margins_respected() {
        let cases = [
            (Rect::new(0.0, 0.0, 20.0, 20.0), Side::Top),
            (Rect::new(1260.0, 0.0, 20.0, 20.0), Side::Right),
            (Rect::new(0.0, 780.0, 20.0, 20.0), Side::Left),
            (Rect::new(1260.0, 780.0, 20.0, 20.0), Side::Bottom),
        ];
        for (anchor, side) in cases {
            let p = place(anchor, (200.0, 120.0), VIEW, side);
            assert!(p.x >= SAFE_MARGIN - 0.01, "{p:?}");
            assert!(p.y >= SAFE_MARGIN - 0.01, "{p:?}");
            assert!(p.x + 200.0 <= VIEW.w - SAFE_MARGIN + 0.01, "{p:?}");
            assert!(p.y + 120.0 <= VIEW.h - SAFE_MARGIN + 0.01, "{p:?}");
        }
    }

    #[test]
    fn point_tooltip_flips_above_cursor() {
        let p = place_point((640.0, 760.0), (180.0, 40.0), VIEW, Side::Bottom);
        assert_eq!(p.side, Side::Top);
        assert_eq!(p.y, 760.0 - 8.0 - 40.0);
    }

    #[test]
    fn pane_local_popover_stays_inside_reader() {
        // 1040 窗并开信息栏（侧栏 224 + 列表 236 + 信息栏 297）：真实面板约 283，不抬高到 360。
        let narrow = pane_width(1040.0, 224.0, 236.0, 297.0);
        assert!((narrow - 283.0).abs() < 0.01);
        let pane = pane_width(1704.0, 224.0, 326.0, 0.0);
        assert_eq!(pane, 1154.0);
        // 非 macOS 让出窗口控制区 124 + 右侧 14 + 旧右偏移 90。
        let desired_x = pane - (14.0 + 124.0) - 90.0 - 236.0;
        assert_eq!(desired_x, 690.0);
        assert!(desired_x >= 16.0);
        assert!(desired_x + 236.0 <= pane - 16.0);
    }

    #[test]
    fn height_from_keeps_bottom_safe_margin() {
        assert_eq!(height_from(VIEW, 100.0), 684.0);
        assert_eq!(height_from(VIEW, 10_000.0), 0.0);
    }

    #[test]
    fn clamp_into_keeps_context_menu_inside() {
        let p = clamp_into((1270.0, 790.0), (224.0, 320.0), VIEW);
        assert_eq!(p.x, 1280.0 - 16.0 - 224.0);
        assert_eq!(p.y, 800.0 - 16.0 - 320.0);
        assert_eq!(p.max_height, None);
    }

    #[test]
    fn clamp_into_caps_overlong_menu() {
        let p = clamp_into((600.0, 300.0), (224.0, 900.0), VIEW);
        assert_eq!(p.max_height, Some(768.0));
        assert_eq!(p.y, 16.0);
    }
}
