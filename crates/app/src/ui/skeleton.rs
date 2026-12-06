//! 017 · 等待状态与同形骨架屏。
//!
//! - [`DelayedLoading`] 防闪烁状态机：前 300ms 不出现骨架；一旦出现至少保留 500ms，
//!   避免“骨架闪一下就消失”。晋升骨架由每帧唯一的 `tick(now, can_show_skeleton)` 驱动：
//!   只有当前没有旧列表、没有错误且已打开图库时才允许出现，刷新已有列表时绝不空转。
//! - 骨架占位视图与真实剪藏卡片 / 图库瀑布流卡片同尺寸：浅色 `#EAEAEF`、
//!   深色 `rgba(255,255,255,0.08)`，带温和呼吸与横向扫光（纯 GPUI 几何，不转圈）。

use crate::palette::{alpha_mul, Palette};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::time::{Duration, Instant};

/// 出现骨架前的静默期。
pub const SKELETON_DELAY_MS: u64 = 300;
/// 骨架出现后的最短可见时长。
pub const SKELETON_MIN_VISIBLE_MS: u64 = 500;
/// 呼吸/扫光周期（秒）。
const SHIMMER_PERIOD: f32 = 1.6;

/// 带防闪烁的延迟加载状态机。
#[derive(Clone, Debug, Default)]
pub struct DelayedLoading {
    /// 本轮加载开始时间（骨架尚未出现或已出现都保留）。
    started: Option<Instant>,
    /// 骨架首次出现时间；`None` 表示还没到 300ms 或当前不允许展示。
    shown_at: Option<Instant>,
    /// 数据已到但要等最短展示时长结束的时间点。
    hide_at: Option<Instant>,
}

impl DelayedLoading {
    pub fn new() -> Self {
        Self::default()
    }

    /// 开始一轮加载。重复调用（已有加载在途）不会重置延时或最短展示。
    pub fn start(&mut self, now: Instant) {
        if self.started.is_none() {
            self.started = Some(now);
        }
        // 新一轮数据在途：取消待隐藏，骨架继续保持稳定，不闪回。
        self.hide_at = None;
    }

    /// 数据处理完成。
    pub fn finish(&mut self, now: Instant) {
        if self.started.is_none() {
            return;
        }
        match self.shown_at {
            Some(shown) => {
                let earliest = shown + Duration::from_millis(SKELETON_MIN_VISIBLE_MS);
                self.hide_at = Some(if now < earliest { earliest } else { now });
            }
            None => {
                // 从未展示过骨架：直接归位，不补闪。
                self.reset();
            }
        }
    }

    /// 骨架首次展示的稳定时间点，供扫光相位计算使用。
    pub fn shown_at(&self) -> Option<Instant> {
        self.shown_at
    }

    /// 是否应该展示骨架（严格以已晋升的 `shown_at` 为准）。
    pub fn is_visible(&self, now: Instant) -> bool {
        let Some(shown) = self.shown_at else {
            return false;
        };
        match self.hide_at {
            Some(hide) => now < hide,
            None => now >= shown,
        }
    }

    /// 是否有加载在途（含尚未到展示阈值的静默期）。
    pub fn is_pending(&self) -> bool {
        self.started.is_some()
    }

    /// 推进状态：只有 `can_show_skeleton` 为真时才允许在 300ms 后晋升展示；
    /// 已有旧列表时直接返回 `false`，不请求动画帧、绝不设置 `shown_at`。
    /// 返回是否需要继续驱动帧动画。
    pub fn tick(&mut self, now: Instant, can_show_skeleton: bool) -> bool {
        let Some(started) = self.started else {
            return false;
        };
        if let Some(hide) = self.hide_at {
            if now >= hide {
                self.reset();
                return false;
            }
        }
        if self.shown_at.is_none() {
            if !can_show_skeleton {
                // 有旧数据可看：保留 started 等待数据返回，但不空转、不闪骨架。
                return false;
            }
            if now.duration_since(started) < Duration::from_millis(SKELETON_DELAY_MS) {
                // 静默期：继续 tick，准时切到骨架。
                return true;
            }
            self.shown_at = Some(now);
        }
        self.is_visible(now)
    }

    pub fn reset(&mut self) {
        self.started = None;
        self.shown_at = None;
        self.hide_at = None;
    }
}

/// 呼吸 + 扫光相位（按稳定起点计算，返回值 0..1）。
///
/// 必须以骨架首次展示 / 应用启动这类稳定时间点为 origin；不能传“当帧刚创建的 now”，
/// 否则 `now - origin` 恒为 0，扫光永远停在起点。
pub fn shimmer_phase(origin: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(origin)
        .as_secs_f32()
        .rem_euclid(SHIMMER_PERIOD)
        / SHIMMER_PERIOD
}

fn breath(phase: f32) -> f32 {
    // 0.62 ~ 1.0，柔和起伏不抢眼。
    let wave = (phase * std::f32::consts::TAU).sin() * 0.5 + 0.5;
    0.62 + 0.38 * wave
}

/// 骨架块基色。浅色 `#EAEAEF`；深色 `rgba(255,255,255,0.08)`。
pub fn skeleton_base(p: &Palette) -> Hsla {
    if p.is_dark {
        let mut c: Hsla = gpui_kit::white();
        c.a = 0.08;
        c
    } else {
        use gpui_kit::rgb;
        rgb(0xEAEAEF).into()
    }
}

/// 与卡片同圆角的骨架块，内置呼吸与扫光。
pub fn skeleton_block(p: &Palette, w: f32, h: f32, radius: f32, phase: f32) -> Div {
    let base = alpha_mul(skeleton_base(p), breath(phase));
    let sweep_w = (w * 0.38).max(24.0);
    let travel = w + sweep_w;
    let left = phase * travel - sweep_w;
    let sweep = if p.is_dark {
        let mut c: Hsla = white();
        c.a = 0.045;
        c
    } else {
        let mut c: Hsla = white();
        c.a = 0.30;
        c
    };
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .rounded(px(radius))
        .bg(base)
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(left))
                .w(px(sweep_w))
                .bg(sweep),
        )
}

/// 剪藏列表卡片骨架：大封面 + 标题两行 + 来源行，尺寸与真实剪藏卡一致。
pub fn skeleton_feed_card(p: &Palette, w: f32, cover_h: f32, card_h: f32, phase: f32) -> Div {
    div()
        .w(px(w))
        .h(px(card_h))
        .rounded(px(10.))
        .bg(p.raised)
        .border_1()
        .border_color(p.card_border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(skeleton_block(p, w - 2.0, cover_h, 9.0, phase))
        .child(
            v_flex()
                .flex_1()
                .min_h(px(0.))
                .px(px(10.))
                .py(px(8.))
                .gap(px(6.))
                .child(skeleton_block(p, (w * 0.72).max(40.), 9.0, 4.5, phase))
                .child(skeleton_block(p, (w * 0.46).max(28.), 8.0, 4.0, phase))
                .child(div().flex_1())
                .child(skeleton_block(p, (w * 0.30).max(24.), 7.0, 3.5, phase)),
        )
}

/// 图库瀑布流卡片骨架：与真实图片卡同尺寸（全出血）。
pub fn skeleton_tile(p: &Palette, w: f32, h: f32, phase: f32) -> Div {
    skeleton_block(p, w, h, 10.0, phase)
}

/// 列表行骨架：缩略图 + 两行文字 + 右侧元信息。
pub fn skeleton_list_row(p: &Palette, w: f32, h: f32, phase: f32) -> Div {
    h_flex()
        .w(px(w))
        .h(px(h))
        .px(px(10.))
        .gap(px(12.))
        .items_center()
        .child(skeleton_block(p, h - 12.0, h - 12.0, 8.0, phase))
        .child(
            v_flex()
                .flex_1()
                .gap(px(7.))
                .child(skeleton_block(p, (w * 0.34).max(60.), 9.0, 4.5, phase))
                .child(skeleton_block(p, (w * 0.18).max(40.), 8.0, 4.0, phase)),
        )
        .child(skeleton_block(p, 54.0, 8.0, 4.0, phase))
}

#[cfg(test)]
mod tests {
    // 父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，测试模块改用显式导入。
    use super::{shimmer_phase, DelayedLoading};
    use std::time::{Duration, Instant};

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn hidden_during_first_300ms() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        assert!(!l.is_visible(at(t0, 0)));
        assert!(l.tick(at(t0, 0), true));
        assert!(!l.is_visible(at(t0, 299)));
        assert!(l.is_pending());
    }

    #[test]
    fn appears_at_300ms_when_allowed() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        assert!(!l.is_visible(at(t0, 299)));
        assert!(l.tick(at(t0, 300), true));
        assert!(l.is_visible(at(t0, 300)));
        assert_eq!(l.shown_at(), Some(at(t0, 300)));
        assert!(l.is_visible(at(t0, 310)));
    }

    #[test]
    fn fast_completion_never_shows_skeleton() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        l.finish(at(t0, 120));
        assert!(!l.is_visible(at(t0, 320)));
        assert!(!l.tick(at(t0, 320), true));
        assert!(!l.is_pending());
    }

    #[test]
    fn shown_skeleton_holds_at_least_500ms() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        assert!(l.tick(at(t0, 305), true));
        assert!(l.is_visible(at(t0, 305)));
        l.finish(at(t0, 340));
        assert!(l.is_visible(at(t0, 500)));
        assert!(l.is_visible(at(t0, 804)));
        assert!(!l.tick(at(t0, 805), true));
        assert!(!l.is_visible(at(t0, 805)));
        assert!(!l.is_pending());
    }

    #[test]
    fn completion_after_min_hold_hides_immediately() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        let _ = l.tick(at(t0, 300), true);
        l.finish(at(t0, 900));
        assert!(!l.is_visible(at(t0, 900)));
        assert!(!l.tick(at(t0, 900), true));
        assert!(!l.is_pending());
    }

    #[test]
    fn repeated_start_keeps_min_hold_and_visibility() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        let _ = l.tick(at(t0, 300), true);
        l.finish(at(t0, 320));
        // 数据刚回又立刻发起下一次查询：不能闪回空白。
        l.start(at(t0, 340));
        assert!(l.is_visible(at(t0, 400)));
        l.finish(at(t0, 500));
        // 第一次展示的 500ms 下限（300+500=800）仍然生效。
        assert!(l.is_visible(at(t0, 790)));
        let _ = l.tick(at(t0, 830), true);
        assert!(!l.is_visible(at(t0, 830)));
    }

    #[test]
    fn existing_list_never_promotes_skeleton_or_spins() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        // 有旧数据：即使超过 300ms，也不得展示骨架、不得请求动画帧。
        assert!(!l.tick(at(t0, 1000), false));
        assert!(!l.is_visible(at(t0, 1000)));
        assert_eq!(l.shown_at(), None);
        // 数据返回后正常归位。
        l.finish(at(t0, 1010));
        assert!(!l.is_pending());
    }

    #[test]
    fn promotion_waits_for_eligible_frame() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        // 慢查询期间旧列表还在：不允许晋升。
        assert!(!l.tick(at(t0, 400), false));
        assert_eq!(l.shown_at(), None);
        // 视图清空后第一帧才晋升，最短展示从这一帧起算。
        assert!(l.tick(at(t0, 450), true));
        assert_eq!(l.shown_at(), Some(at(t0, 450)));
        l.finish(at(t0, 460));
        assert!(l.is_visible(at(t0, 940)));
        assert!(!l.is_visible(at(t0, 951)));
    }

    #[test]
    fn slow_query_returning_empty_does_not_flash_skeleton() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        // 旧列表在：一直不允许骨架。
        assert!(!l.tick(at(t0, 500), false));
        // 查询直接返回空：finish 在从未展示时立即归位，随后直接显示空状态。
        l.finish(at(t0, 520));
        assert!(!l.is_visible(at(t0, 520)));
        assert!(!l.tick(at(t0, 521), true));
        assert!(!l.is_pending());
    }

    #[test]
    fn reset_clears_everything() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        let _ = l.tick(at(t0, 300), true);
        l.reset();
        assert!(!l.is_pending());
        assert!(!l.is_visible(at(t0, 900)));
        assert_eq!(l.shown_at(), None);
    }

    #[test]
    fn shimmer_phase_advances_from_stable_origin() {
        let origin = Instant::now();
        assert!(shimmer_phase(origin, origin).abs() < 1e-6);
        let a = shimmer_phase(origin, at(origin, 320));
        let b = shimmer_phase(origin, at(origin, 640));
        assert!(a > 0.0 && a < 1.0);
        assert!(b > a);
        assert!(shimmer_phase(origin, at(origin, 9000)) < 1.0);
        // origin 在未来时（异常时钟）饱和为 0，而不是回绕或 panic。
        assert_eq!(shimmer_phase(origin, origin - Duration::from_millis(5)), 0.0);
    }
}
