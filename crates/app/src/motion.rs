//! UI-SPEC 第 6 节的动效基元，全部集中在这里，调用处只引用不新造数字。
//!
//! - 150ms 悬停/按下：`approach` + `HOVER_MS`
//! - 400ms 阻尼弹簧（过冲约 4%，可中途打断）：`Spring`
//! - 400ms cubic-bezier(.3,.2,.2,1)：`Tween::panel`
//! - 260ms 淡入 / 180ms 淡出：`FADE_IN_MS` / `FADE_OUT_MS`
//! - 浮层 220ms 进 / 160ms 出（下移 4px、0.98→1）：`OVERLAY_IN_MS` / `OVERLAY_OUT_MS`
//! - 分段控件共享滑块 220ms 平移：`SEG_SLIDE_MS` / `SegSlide`
//! - 数字滚动：`Spring` 驱动 `RollingNumber`

use std::time::Duration;
use web_time::Instant;

pub const HOVER_MS: f32 = 150.0;
pub const PANEL_MS: f32 = 400.0;
pub const FADE_IN_MS: f32 = 260.0;
pub const FADE_OUT_MS: f32 = 180.0;
pub const OVERLAY_IN_MS: f32 = 220.0;
pub const OVERLAY_OUT_MS: f32 = 160.0;
/// 浮层从锚点方向下移的像素量（规格：4px）。
pub const OVERLAY_SHIFT_PX: f32 = 4.0;
pub const OVERLAY_SCALE_FROM: f32 = 0.98;
/// 「剪藏 | 图像」共享滑块底座平移时长（cubic 缓出，规格 200–260ms）。
pub const SEG_SLIDE_MS: f32 = 220.0;
/// Quiet 仓库行悬停微动效（规格：160–220ms ease-out；只动图标姿态，不改行高）。
pub const QUIET_HOVER_MS: f32 = 180.0;
/// Quiet 仓库首次导入的一次性入场（淡入 + 2px 轻位移，只播一次）。
pub const QUIET_ENTER_MS: f32 = 220.0;
/// 仓库行首次导入入场的位移量（px）。
pub const QUIET_ENTER_SHIFT_PX: f32 = 2.0;

/// Quiet 图标静态姿态：24 网格坐标。
/// 静置=文件夹 + 河马脸 + 袋口线（口微开的 b 姿态）；悬停=袋口线随进度下沉、整脸连同纸角冒出。
pub const QUIET_FACE_REST_DY: f32 = 2.6;
pub const QUIET_FACE_END_DY: f32 = -6.0;
pub const QUIET_SEAM_REST: f32 = 14.9;
pub const QUIET_SEAM_END: f32 = 19.2;
/// 面部层裁剪线在袋口线以上的余量（袋口线本身不被裁剪）。
pub const QUIET_SEAM_CLIP_GAP: f32 = 0.55;

/// 仅 devtools：把 Quiet 仓库行的微动效冻结在指定进度，便于逐帧截图取证。
/// 正常运行时各字段为空，渲染与交互完全走真实补间。
#[derive(Clone, Default, Debug)]
pub struct QuietMotionHold {
    /// 悬停进度：仓库名 + 0..=1（空 = 走真实逐行补间）。
    pub hover: Option<(String, f32)>,
    /// 入场进度：仓库名 + 0..=1（空 = 走真实入场 Tween）。
    pub enter: Option<(String, f32)>,
}

/// Quiet 图标逐帧姿态：进度 → 脸部位移 / 袋口线位置 / 面部裁剪高度（24 网格）。
///
/// 只影响图标的层内偏移与裁剪高度，不参与行布局：
/// 行高、图标占位与滚动位置在任意进度下恒定。
pub struct QuietFaceFrame {
    pub face_dy: f32,
    pub seam_y: f32,
    pub clip_y: f32,
}

pub fn quiet_face_frame(progress: f32) -> QuietFaceFrame {
    let p = progress.clamp(0., 1.);
    let seam_y = QUIET_SEAM_REST + (QUIET_SEAM_END - QUIET_SEAM_REST) * p;
    QuietFaceFrame {
        face_dy: QUIET_FACE_REST_DY + (QUIET_FACE_END_DY - QUIET_FACE_REST_DY) * p,
        seam_y,
        clip_y: seam_y - QUIET_SEAM_CLIP_GAP,
    }
}

/// 首次导入入场的帧映射：进度 → (行下移 px, 整行透明度)。
pub fn quiet_enter_frame(progress: f32) -> (f32, f32) {
    let p = progress.clamp(0., 1.);
    (QUIET_ENTER_SHIFT_PX * (1.0 - p), p)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1.0 - (1.0 - t).powi(3)
}

pub fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * t
}

/// cubic-bezier(x1,y1,x2,y2) 求值（x 轴牛顿迭代）。
pub fn cubic_bezier(p1x: f32, p1y: f32, p2x: f32, p2y: f32) -> impl Fn(f32) -> f32 {
    move |t: f32| {
        let t = t.clamp(0., 1.);
        let x = bezier_axis(t, p1x, p2x) - t;
        let mut u = t;
        for _ in 0..4 {
            let f = bezier_axis(u, p1x, p2x) - t;
            let d = bezier_deriv(u, p1x, p2x);
            if d.abs() < 1e-6 {
                break;
            }
            u = (u - f / d).clamp(0., 1.);
        }
        let _ = x;
        bezier_axis(u, p1y, p2y)
    }
}

fn bezier_axis(t: f32, a: f32, b: f32) -> f32 {
    let mt = 1.0 - t;
    3.0 * mt * mt * t * a + 3.0 * mt * t * t * b + t * t * t
}

fn bezier_deriv(t: f32, a: f32, b: f32) -> f32 {
    let mt = 1.0 - t;
    3.0 * mt * mt * a + 6.0 * mt * t * (b - a) + 3.0 * t * t * (1.0 - b)
}

/// 规格里的面板曲线 cubic-bezier(.3,.2,.2,1)。
pub fn panel_curve(t: f32) -> f32 {
    cubic_bezier(0.3, 0.2, 0.2, 1.0)(t)
}

/// 指数逼近，约 `ms` 毫秒内基本落定（悬停等颜色过渡）。
pub fn approach(current: f32, target: f32, dt: f32, ms: f32) -> f32 {
    if (target - current).abs() < 0.001 {
        return target;
    }
    let tau = (ms * 0.35).max(1.0) / 1000.0;
    let k = 1.0 - (-dt / tau).exp();
    current + (target - current) * k.clamp(0., 1.)
}

/// 400ms 阻尼弹簧：zeta=0.72 对应约 4% 过冲；target 改了立即从当前位置/速度继续，天然可打断。
#[derive(Clone)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    velocity: f32,
    omega: f32,
    zeta: f32,
}

impl Spring {
    pub fn new(value: f32) -> Self {
        Self {
            value,
            target: value,
            velocity: 0.0,
            // 周期约 400ms
            omega: std::f32::consts::TAU / 0.4,
            zeta: 0.72,
        }
    }

    pub fn set(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// 返回 true 表示仍在动，需要继续请求动画帧。
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 1.0 / 30.0);
        let x = self.value - self.target;
        let acc = -self.omega * self.omega * x - 2.0 * self.zeta * self.omega * self.velocity;
        self.velocity += acc * dt;
        self.value += self.velocity * dt;
        if x.abs() < 0.02 && self.velocity.abs() < 0.5 {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

#[derive(Clone, Copy)]
pub enum Curve {
    EaseOut,
    EaseIn,
    Linear,
    Panel,
}

impl Curve {
    pub fn eval(self, t: f32) -> f32 {
        match self {
            Curve::EaseOut => ease_out_cubic(t),
            Curve::EaseIn => ease_in_cubic(t),
            Curve::Linear => t.clamp(0., 1.),
            Curve::Panel => panel_curve(t),
        }
    }
}

/// 固定时长的补间；重设目标时从当前值重新起跑。
#[derive(Clone)]
pub struct Tween {
    from: f32,
    to: f32,
    started: Option<Instant>,
    dur: Duration,
    curve: Curve,
}

impl Tween {
    pub fn new(initial: f32) -> Self {
        Self {
            from: initial,
            to: initial,
            started: None,
            dur: Duration::from_millis(1),
            curve: Curve::Linear,
        }
    }

    pub fn value(&self, now: Instant) -> f32 {
        let Some(started) = self.started else {
            return self.to;
        };
        let t = (now - started).as_secs_f32() / self.dur.as_secs_f32().max(1e-6);
        if t >= 1.0 {
            self.to
        } else {
            self.from + (self.to - self.from) * self.curve.eval(t)
        }
    }

    pub fn done(&self, now: Instant) -> bool {
        match self.started {
            None => true,
            Some(s) => now - s >= self.dur,
        }
    }

    pub fn retarget(&mut self, to: f32, dur_ms: f32, curve: Curve, now: Instant) {
        if (to - self.to).abs() < 1e-4 && !self.done(now) {
            return;
        }
        self.from = self.value(now);
        self.to = to;
        self.dur = Duration::from_millis(dur_ms.max(1.) as u64);
        self.curve = curve;
        self.started = Some(now);
    }

    pub fn jump(&mut self, value: f32) {
        self.from = value;
        self.to = value;
        self.started = None;
    }
}

/// 分段控件共享滑块相位：0..=1 的底座位置，切换时按 `SEG_SLIDE_MS` 缓出平移；
/// 目标变化从当前行程位置接力（快速连点可中途反向），减少动态效果时瞬时落位。
#[derive(Clone)]
pub struct SegSlide {
    tween: Tween,
}

impl SegSlide {
    pub fn new(initial: f32) -> Self {
        let initial = initial.clamp(0., 1.);
        Self {
            tween: Tween::new(initial),
        }
    }

    /// 目标相位变化：正常动画从当前位置接力；`reduce_motion` 为真时直接落位。
    pub fn set(&mut self, target: f32, reduce_motion: bool, now: Instant) {
        let target = target.clamp(0., 1.);
        if reduce_motion {
            self.tween.jump(target);
        } else {
            self.tween
                .retarget(target, SEG_SLIDE_MS, Curve::EaseOut, now);
        }
    }

    /// 无动画落位（打开新文章复位等）。
    pub fn jump(&mut self, value: f32) {
        self.tween.jump(value.clamp(0., 1.));
    }

    pub fn value(&self, now: Instant) -> f32 {
        self.tween.value(now).clamp(0., 1.)
    }

    pub fn done(&self, now: Instant) -> bool {
        self.tween.done(now)
    }
}

/// 数量滚动：目标变化时按弹簧滚过整数值。
#[derive(Clone)]
pub struct RollingNumber {
    spring: Spring,
}

impl RollingNumber {
    pub fn new(value: usize) -> Self {
        Self {
            spring: Spring::new(value as f32),
        }
    }

    pub fn set(&mut self, value: usize) {
        self.spring.set(value as f32);
    }

    pub fn value(&self) -> usize {
        self.spring.value.round().max(0.) as usize
    }

    pub fn step(&mut self, dt: f32) -> bool {
        self.spring.step(dt)
    }
}

/// 浮层开合参数：进度 0..=1 → 位移/缩放/透明度。
pub struct OverlayFrame {
    pub alpha: f32,
    pub translate_y: f32,
    pub scale: f32,
}

pub fn overlay_frame(progress: f32) -> OverlayFrame {
    let p = progress.clamp(0., 1.);
    OverlayFrame {
        alpha: p,
        translate_y: OVERLAY_SHIFT_PX * (1.0 - p),
        scale: OVERLAY_SCALE_FROM + (1.0 - OVERLAY_SCALE_FROM) * p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_overshoots_about_4_percent() {
        let mut s = Spring::new(0.0);
        s.set(100.0);
        let mut peak: f32 = 0.0;
        let mut t = 0.0;
        while t < 2.0 {
            s.step(1.0 / 144.0);
            peak = peak.max(s.value);
            t += 1.0 / 144.0;
        }
        let overshoot = (peak - 100.0) / 100.0;
        assert!(overshoot > 0.02 && overshoot < 0.07, "overshoot={overshoot}");
    }

    #[test]
    fn tween_reaches_target() {
        let now = Instant::now();
        let mut tw = Tween::new(0.0);
        tw.retarget(1.0, 220.0, Curve::EaseOut, now);
        assert!(tw.value(now + Duration::from_millis(400)) >= 0.999);
    }

    #[test]
    fn tween_retarget_continues_from_current_position() {
        let now = Instant::now();
        let mut tw = Tween::new(0.0);
        tw.retarget(1.0, SEG_SLIDE_MS, Curve::EaseOut, now);
        let mid = tw.value(now + Duration::from_millis(110));
        assert!(mid > 0.05 && mid < 0.99);
        // 中途反向：必须从当前位置接力，不能闪回原点。
        let flip_at = now + Duration::from_millis(110);
        tw.retarget(0.0, SEG_SLIDE_MS, Curve::EaseOut, flip_at);
        let after = tw.value(flip_at);
        assert!((after - mid).abs() < 1e-4, "flip={after} mid={mid}");
        assert!(tw.value(flip_at + Duration::from_millis(400)) <= 1e-3);
    }

    #[test]
    fn seg_slide_duration_stays_in_spec_range() {
        assert!((200.0..=260.0).contains(&SEG_SLIDE_MS));
    }

    #[test]
    fn quiet_motion_duration_and_frames_stay_in_spec() {
        // 契约：悬停微动效 160–220ms ease-out；冒头幅度约图标高的 25–30%。
        assert!((160.0..=220.0).contains(&QUIET_HOVER_MS));
        assert!((200.0..=260.0).contains(&QUIET_ENTER_MS));
        let rest = quiet_face_frame(0.0);
        assert!((rest.face_dy - QUIET_FACE_REST_DY).abs() < 1e-4);
        assert!((rest.seam_y - QUIET_SEAM_REST).abs() < 1e-4);
        // 静置=口微开的 b 姿态：袋口线在图标中上部，面部从缝上露出且被缝线裁剪。
        assert!(rest.seam_y < 16.0, "静置袋口线应在中上部可见，seam_y={}", rest.seam_y);
        assert!((rest.clip_y - (rest.seam_y - QUIET_SEAM_CLIP_GAP)).abs() < 1e-4);
        assert!(rest.clip_y < rest.seam_y);
        assert!(rest.face_dy > 0.0, "静置脸在袋口下方起点之上（口微开）");
        let end = quiet_face_frame(1.0);
        assert!((end.face_dy - QUIET_FACE_END_DY).abs() < 1e-4);
        assert!((end.seam_y - QUIET_SEAM_END).abs() < 1e-4);
        assert!((end.clip_y - (end.seam_y - QUIET_SEAM_CLIP_GAP)).abs() < 1e-4);
        // 袋口线在悬停中下沉，与脸升起方向相反。
        assert!(end.seam_y > rest.seam_y);
        // 静置→悬停总位移 8.6 网格（≈30% 图标高，24px 下 ≈8.6px）。
        let travel = QUIET_FACE_REST_DY - QUIET_FACE_END_DY;
        assert!((travel - 8.6).abs() < 1e-4, "travel={travel}");
        // 悬停终态：整张脸（颏约 17）明显高出袋口线。
        assert!(17.0 + QUIET_FACE_END_DY < QUIET_SEAM_END - 2.0);
        // 越界进度必须夹紧。
        let clamp_hi = quiet_face_frame(2.0);
        assert!((clamp_hi.face_dy - QUIET_FACE_END_DY).abs() < 1e-4);
        let clamp_lo = quiet_face_frame(-1.0);
        assert!((clamp_lo.face_dy - QUIET_FACE_REST_DY).abs() < 1e-4);
        let (dy0, op0) = quiet_enter_frame(0.0);
        assert_eq!((dy0, op0), (QUIET_ENTER_SHIFT_PX, 0.0));
        let (dy1, op1) = quiet_enter_frame(1.0);
        assert_eq!((dy1, op1), (0.0, 1.0), "入场终态与静态行完全一致");
    }

    #[test]
    fn seg_slide_maps_phase_endpoints_and_clamps() {
        let now = Instant::now();
        let mut seg = SegSlide::new(0.0);
        assert_eq!(seg.value(now), 0.0);
        seg.set(1.0, false, now);
        assert_eq!(seg.value(now + Duration::from_millis(400)), 1.0);
        // 越界输入一律钳制在 0..=1，滑块不会跑出槽底。
        seg.set(5.0, true, now);
        assert_eq!(seg.value(now), 1.0);
        seg.set(-3.0, true, now);
        assert_eq!(seg.value(now), 0.0);
        assert_eq!(SegSlide::new(9.0).value(now), 1.0);
    }

    #[test]
    fn seg_slide_interrupt_is_continuous_and_reaches_target() {
        let now = Instant::now();
        let mut seg = SegSlide::new(0.0);
        seg.set(1.0, false, now);
        let flip_at = now + Duration::from_millis(100);
        let mid = seg.value(flip_at);
        assert!(mid > 0.05 && mid < 0.99, "mid={mid}");
        // 中途反向：从当前位置接力，不回原点重来。
        seg.set(0.0, false, flip_at);
        assert!((seg.value(flip_at) - mid).abs() < 1e-4);
        assert!(seg.value(flip_at + Duration::from_millis(60)) < mid);
        assert!(seg.value(flip_at + Duration::from_millis(400)) <= 1e-3);
        // 中途再次正向：同样从当前位置直接接力。
        let again = flip_at + Duration::from_millis(60);
        let pos = seg.value(again);
        seg.set(1.0, false, again);
        assert!((seg.value(again) - pos).abs() < 1e-4);
        assert!(seg.value(again + Duration::from_millis(400)) >= 0.999);
    }

    #[test]
    fn seg_slide_reduce_motion_lands_immediately() {
        let now = Instant::now();
        let mut seg = SegSlide::new(0.0);
        seg.set(1.0, false, now);
        let mid = now + Duration::from_millis(80);
        assert!(!seg.done(mid) && seg.value(mid) < 1.0);
        // 动画途中切到「减少动态效果」：下一次 set 立刻落位，不再补帧。
        seg.set(0.0, true, mid);
        assert_eq!(seg.value(mid), 0.0);
        assert!(seg.done(mid));
        seg.set(1.0, true, mid);
        assert_eq!(seg.value(mid), 1.0);
        assert!(seg.done(mid));
    }
}
