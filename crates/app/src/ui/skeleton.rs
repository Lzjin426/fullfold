//! 017 · 等待状态与同形骨架屏。
//!
//! - [`DelayedLoading`] 防闪烁状态机：前 300ms 不出现骨架；一旦出现至少保留 500ms，
//!   避免“骨架闪一下就消失”。刷新已有列表时由渲染层保留旧数据，不进入骨架。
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
    /// 骨架首次出现时间；`None` 表示还没到 300ms。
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
                // 从未展示过骨架（无论是否恰好越过阈值）：直接归位，不补闪。
                self.reset();
            }
        }
    }

    /// 是否应该展示骨架。
    pub fn is_visible(&self, now: Instant) -> bool {
        if let Some(shown) = self.shown_at {
            return match self.hide_at {
                Some(hide) => now < hide,
                None => now >= shown,
            };
        }
        self.started
            .map(|s| now.duration_since(s) >= Duration::from_millis(SKELETON_DELAY_MS))
            .unwrap_or(false)
    }

    /// 是否有加载在途（含尚未到展示阈值的静默期）。
    pub fn is_pending(&self) -> bool {
        self.started.is_some()
    }

    /// 推进状态：越过延时阈值时记录展示时间；到达最短展示终点后清理。
    /// 返回是否需要继续驱动帧动画。
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(started) = self.started else {
            return false;
        };
        if self.shown_at.is_none()
            && now.duration_since(started) >= Duration::from_millis(SKELETON_DELAY_MS)
        {
            self.shown_at = Some(now);
        }
        if let Some(hide) = self.hide_at {
            if now >= hide {
                self.reset();
                return false;
            }
        }
        if self.is_visible(now) {
            return true;
        }
        // 仍在 300ms 静默期：继续 tick，准时切到骨架。
        self.shown_at.is_none()
    }

    pub fn reset(&mut self) {
        self.started = None;
        self.shown_at = None;
        self.hide_at = None;
    }
}

/// 呼吸 + 扫光的相位（秒）。
pub fn shimmer_phase(now: Instant) -> f32 {
    now.elapsed().as_secs_f32().rem_euclid(SHIMMER_PERIOD) / SHIMMER_PERIOD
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
pub fn skeleton_block(
    p: &Palette,
    w: f32,
    h: f32,
    radius: f32,
    phase: f32,
) -> Div {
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

/// 剪藏列表卡片骨架：大封面 + 标题两行 + 来源行，尺寸与 `clip_feed_card` 接近。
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
    use super::DelayedLoading;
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
        assert!(!l.is_visible(at(t0, 299)));
        assert!(l.is_pending());
    }

    #[test]
    fn appears_at_300ms() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        assert!(l.is_visible(at(t0, 300)));
        assert!(l.tick(at(t0, 300)));
        assert!(l.is_visible(at(t0, 310)));
    }

    #[test]
    fn fast_completion_never_shows_skeleton() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        l.finish(at(t0, 120));
        assert!(!l.is_visible(at(t0, 320)));
        assert!(!l.is_pending());
    }

    #[test]
    fn shown_skeleton_holds_at_least_500ms() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        // 刚好越过阈值，渲染层在 305ms 记录展示时间。
        assert!(l.tick(at(t0, 305)));
        assert!(l.is_visible(at(t0, 305)));
        l.finish(at(t0, 340));
        assert!(l.is_visible(at(t0, 500)));
        assert!(l.is_visible(at(t0, 804)));
        assert!(!l.tick(at(t0, 805)));
        assert!(!l.is_visible(at(t0, 805)));
        assert!(!l.is_pending());
    }

    #[test]
    fn completion_after_min_hold_hides_immediately() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        let _ = l.tick(at(t0, 300));
        l.finish(at(t0, 900));
        assert!(!l.is_visible(at(t0, 900)));
        assert!(!l.tick(at(t0, 900)));
        assert!(!l.is_pending());
    }

    #[test]
    fn repeated_start_keeps_min_hold_and_visibility() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        let _ = l.tick(at(t0, 300));
        l.finish(at(t0, 320));
        // 数据刚回又立刻发起下一次查询：不能闪回空白。
        l.start(at(t0, 340));
        assert!(l.is_visible(at(t0, 400)));
        l.finish(at(t0, 500));
        // 第一次展示的 500ms 下限（300+500=800）仍然生效。
        assert!(l.is_visible(at(t0, 790)));
        let _ = l.tick(at(t0, 830));
        assert!(!l.is_visible(at(t0, 830)));
    }

    #[test]
    fn reset_clears_everything() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        let _ = l.tick(at(t0, 300));
        l.reset();
        assert!(!l.is_pending());
        assert!(!l.is_visible(at(t0, 900)));
    }

    #[test]
    fn tick_promotes_waiting_to_shown() {
        let t0 = Instant::now();
        let mut l = DelayedLoading::new();
        l.start(t0);
        assert!(!l.is_visible(at(t0, 290)));
        assert!(l.tick(at(t0, 290))); // 静默期也需要继续驱动
        assert!(l.tick(at(t0, 310)));
        assert!(l.is_visible(at(t0, 311)));
    }
}
