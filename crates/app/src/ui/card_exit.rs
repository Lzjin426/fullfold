//! 014 · 卡片归档 / 删除顺滑离场。
//!
//! 数据提交永远先于动画：调用方在点击时立即把 patch / trash 发给后台，
//! 本模块只负责“展示层离场”。动画分两段：
//! 1. 220ms 缩隐：缩放 + 轻微上移 + 淡出，曲线 `ease_out_cubic`；
//! 2. 约 480ms 弹簧收拢补位：`1 - exp(-7t) * cos(6t)` 近似（纯函数 [`spring_settle`]），
//!    供布局在卡片消失后平滑补齐空位。
//!
//! 并发上限 3 张：超出的卡片降级为 120ms 快速淡出，避免大批量删除时“满屏乱飞”。
//! 每张卡片都有硬超时清理，撤销时立即取消对应离场态，正常结束后零残留。

use crate::palette::{alpha_mul, mix, Palette};
use gpui_kit::*;
use std::time::Instant;

/// 缩隐段时长。
pub const EXIT_SHRINK_MS: f32 = 220.0;
/// 弹簧补位段时长（420–520ms，取 480ms）。
pub const EXIT_SETTLE_MS: f32 = 480.0;
/// 单张卡片离场态的总时长上限（含弹簧段）。
pub const EXIT_TOTAL_MS: u64 = 520;
/// 降级快速淡出时长。
pub const EXIT_FAST_MS: f32 = 120.0;
/// 同时运行的标准离场动画上限。
pub const EXIT_MAX_CONCURRENT: usize = 3;
/// 硬超时：任何异常情况下都必须在 900ms 内释放。
pub const EXIT_HARD_TIMEOUT_MS: u64 = 900;

/// 弹簧收拢补位曲线：`1 - exp(-7t) * cos(6t)`。
pub fn spring_settle(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (-7.0 * t).exp() * (6.0 * t).cos()
}

fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// 单张卡片的可视离场参数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExitVisual {
    pub opacity: f32,
    pub scale: f32,
    /// 负值表示向上微移（px）。
    pub shift_y: f32,
}

impl ExitVisual {
    pub const NONE: Self = Self {
        opacity: 1.0,
        scale: 1.0,
        shift_y: 0.0,
    };

    pub fn is_moving(self) -> bool {
        self.opacity < 0.999 || self.scale < 0.999 || self.shift_y.abs() > 0.01
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitMode {
    /// 220ms 缩隐 + 弹簧补位。
    Standard,
    /// 超出并发上限或不可见时的 120ms 快速淡出。
    Fast,
}

#[derive(Clone, Debug)]
struct CardExitEntry {
    id: String,
    started: Instant,
    mode: ExitMode,
}

/// 卡片离场状态机。按 item id 去重，统一按时间戳推进，无每卡定时器。
#[derive(Clone, Debug, Default)]
pub struct CardExitTracker {
    entries: Vec<CardExitEntry>,
}

impl CardExitTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_count(&self) -> usize {
        self.entries.len()
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.entries.iter().any(|e| e.id == id)
    }

    /// 登记一批离场卡片。已在离场中的 id 保持原进度，不重新计时。
    /// 返回本次真正新登记的数量。
    pub fn begin<I>(&mut self, ids: I, now: Instant) -> usize
    where
        I: IntoIterator<Item = String>,
    {
        let mut added = 0;
        for id in ids {
            if id.is_empty() || self.is_active(&id) {
                continue;
            }
            let standard_active = self
                .entries
                .iter()
                .filter(|e| e.mode == ExitMode::Standard)
                .count();
            let mode = if standard_active < EXIT_MAX_CONCURRENT {
                ExitMode::Standard
            } else {
                ExitMode::Fast
            };
            self.entries.push(CardExitEntry {
                id,
                started: now,
                mode,
            });
            added += 1;
        }
        added
    }

    /// 撤销时立即取消对应离场态（卡片回到原位，不再继续淡出）。
    pub fn cancel(&mut self, ids: &[String]) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| !ids.contains(&e.id));
        before - self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// 推进并清理已结束的离场态；返回是否还有动画需要继续驱动。
    pub fn step(&mut self, now: Instant) -> bool {
        self.entries.retain(|e| {
            let elapsed = now.duration_since(e.started).as_millis() as u64;
            elapsed < EXIT_HARD_TIMEOUT_MS && elapsed < exit_lifetime_ms(e.mode)
        });
        !self.entries.is_empty()
    }

    /// 当前时刻某张卡片的离场参数；不在离场中返回 `None`。
    pub fn visual(&self, id: &str, now: Instant) -> Option<ExitVisual> {
        let entry = self.entries.iter().find(|e| e.id == id)?;
        let elapsed = now.duration_since(entry.started).as_secs_f32() * 1000.0;
        Some(match entry.mode {
            ExitMode::Standard => {
                let t = ease_out_cubic(elapsed / EXIT_SHRINK_MS);
                ExitVisual {
                    opacity: 1.0 - t,
                    scale: 1.0 - 0.14 * t,
                    shift_y: -5.0 * t,
                }
            }
            ExitMode::Fast => {
                let t = (elapsed / EXIT_FAST_MS).clamp(0.0, 1.0);
                ExitVisual {
                    opacity: 1.0 - t,
                    scale: 1.0,
                    shift_y: 0.0,
                }
            }
        })
    }

    /// 弹簧补位进度（0→1，带轻微过冲）；用于卡片消失后布局收拢。
    pub fn settle_progress(&self, id: &str, now: Instant) -> Option<f32> {
        let entry = self.entries.iter().find(|e| e.id == id)?;
        let elapsed = now.duration_since(entry.started).as_secs_f32() * 1000.0;
        let t = ((elapsed - EXIT_SHRINK_MS) / EXIT_SETTLE_MS).clamp(0.0, 1.0);
        Some(spring_settle(t))
    }
}

fn exit_lifetime_ms(mode: ExitMode) -> u64 {
    match mode {
        ExitMode::Standard => EXIT_TOTAL_MS,
        ExitMode::Fast => EXIT_FAST_MS as u64,
    }
}

/// 把离场参数落到卡片外框上：尺寸收缩（近似缩放）、上移与淡出。
/// 调用方需在父级留出原槽位，避免布局在动画中重排。
pub fn apply_exit(
    div: Div,
    visual: ExitVisual,
    base_w: f32,
    base_h: f32,
    radius: f32,
) -> Div {
    let w = (base_w * visual.scale).max(1.0);
    let h = (base_h * visual.scale).max(1.0);
    let dx = (base_w - w) * 0.5;
    div
        .w(px(w))
        .h(px(h))
        .rounded(px(radius))
        .relative()
        .left(px(dx))
        .top(px(visual.shift_y))
        .opacity(visual.opacity)
}

/// 离场期间的卡片描边/底色：保持与主题一致，仅略微提亮避免“脏边”。
pub fn exit_card_tint(p: &Palette, visual: ExitVisual) -> Hsla {
    mix(p.raised, p.hover, (1.0 - visual.opacity).clamp(0.0, 1.0) * 0.5)
}

/// 骨架/占位在离场槽位里的柔灰衬底（只有 scale 明显缩小时才需要）。
pub fn exit_slot_tint(p: &Palette, visual: ExitVisual) -> Hsla {
    alpha_mul(p.subtle, (1.0 - visual.scale) * 2.0)
}

#[cfg(test)]
mod tests {
    // 父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，测试模块改用显式导入。
    use super::{
        exit_card_tint, exit_slot_tint, spring_settle, CardExitTracker, ExitMode, ExitVisual,
        EXIT_HARD_TIMEOUT_MS, EXIT_MAX_CONCURRENT, EXIT_SHRINK_MS, EXIT_TOTAL_MS,
    };
    use crate::palette::Palette;
    use std::time::{Duration, Instant};

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("item-{i}")).collect()
    }

    #[test]
    fn begin_tracks_and_dedupes() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        assert_eq!(tr.begin(vec!["a".into(), "b".into()], t0), 2);
        assert_eq!(tr.begin(vec!["a".into()], t0), 0);
        assert_eq!(tr.active_count(), 2);
        assert!(tr.is_active("a"));
        assert!(!tr.is_active("c"));
    }

    #[test]
    fn concurrency_caps_standard_exits_at_three() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(5), t0);
        assert_eq!(tr.active_count(), 5);
        let standard = tr
            .entries
            .iter()
            .filter(|e| e.mode == ExitMode::Standard)
            .count();
        let fast = tr
            .entries
            .iter()
            .filter(|e| e.mode == ExitMode::Fast)
            .count();
        assert_eq!(standard, EXIT_MAX_CONCURRENT);
        assert_eq!(fast, 2);
    }

    #[test]
    fn standard_visual_shrinks_moves_and_fades() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        let start = tr.visual("a", t0).unwrap();
        assert_eq!(start, ExitVisual::NONE);
        let mid = tr.visual("a", at(t0, 110)).unwrap();
        assert!(mid.opacity < 1.0 && mid.opacity > 0.0);
        assert!(mid.scale < 1.0);
        assert!(mid.shift_y < 0.0);
        let end = tr.visual("a", at(t0, EXIT_SHRINK_MS as u64)).unwrap();
        assert!(end.opacity <= 0.001);
        assert!((end.scale - 0.86).abs() < 0.01);
    }

    #[test]
    fn fast_visual_fades_but_does_not_scale() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(4), t0);
        // 第 4 个超出并发上限，走快速淡出。
        let v = tr.visual("item-3", at(t0, 60)).unwrap();
        assert!((v.scale - 1.0).abs() < f32::EPSILON);
        assert!(v.opacity < 0.6);
    }

    #[test]
    fn step_cleans_standard_and_fast_after_lifetime() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(4), t0);
        assert!(tr.step(at(t0, 100)));
        assert_eq!(tr.active_count(), 4);
        // fast 卡片 120ms 后释放，standard 仍在。
        assert!(tr.step(at(t0, 130)));
        assert_eq!(tr.active_count(), 3);
        assert!(!tr.step(at(t0, EXIT_TOTAL_MS)));
        assert_eq!(tr.active_count(), 0);
    }

    #[test]
    fn hard_timeout_releases_stuck_entries() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        // 即使时间跳变，也必须在硬超时后清零。
        assert!(!tr.step(at(t0, EXIT_HARD_TIMEOUT_MS)));
        assert_eq!(tr.active_count(), 0);
    }

    #[test]
    fn cancel_removes_only_requested_ids() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        let all = ids(3);
        tr.begin(all.clone(), t0);
        assert_eq!(tr.cancel(&[all[1].clone()]), 1);
        assert!(!tr.is_active(&all[1]));
        assert!(tr.is_active(&all[0]));
        assert_eq!(tr.cancel(&all), 2);
        assert_eq!(tr.active_count(), 0);
        assert!(tr.visual(&all[0], t0).is_none());
    }

    #[test]
    fn spring_settle_curve_is_bounded_and_overshoots_gently() {
        assert!((spring_settle(0.0)).abs() < 1e-5);
        assert!((spring_settle(1.0) - 1.0).abs() < 0.05);
        let peak = (1..100)
            .map(|i| spring_settle(i as f32 / 100.0))
            .fold(0.0f32, f32::max);
        assert!(peak > 1.0, "弹簧应有轻微过冲");
        assert!(peak < 1.2, "过冲必须克制");
    }

    #[test]
    fn settle_progress_starts_after_shrink() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        assert_eq!(tr.settle_progress("a", at(t0, 100)), Some(0.0));
        let mid = tr.settle_progress("a", at(t0, 460)).unwrap();
        assert!(mid > 0.0 && mid <= 1.2);
    }

    #[test]
    fn repeated_begin_does_not_restart_animation() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        let first = tr.visual("a", at(t0, 100)).unwrap();
        tr.begin(vec!["a".into()], at(t0, 100));
        let second = tr.visual("a", at(t0, 110)).unwrap();
        assert!(second.opacity < first.opacity);
    }

    #[test]
    fn cancel_then_rebegin_is_allowed() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        tr.cancel(&["a".into()]);
        assert_eq!(tr.begin(vec!["a".into()], at(t0, 50)), 1);
        assert!(tr.is_active("a"));
    }

    #[test]
    fn visual_is_none_after_finished() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        let _ = tr.step(at(t0, EXIT_TOTAL_MS));
        assert!(tr.visual("a", at(t0, EXIT_TOTAL_MS + 1)).is_none());
    }

    #[test]
    fn empty_ids_are_ignored() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        assert_eq!(tr.begin(vec![String::new()], t0), 0);
        assert_eq!(tr.active_count(), 0);
    }

    #[test]
    fn unused_tint_helpers_stay_in_palette_range() {
        // 仅做编译期覆盖，确保离场色仍由主题派生（不引入硬编码）。
        let p = Palette::light();
        let v = ExitVisual {
            opacity: 0.5,
            scale: 0.9,
            shift_y: -2.0,
        };
        assert!(exit_card_tint(&p, v).a > 0.0);
        assert!(exit_slot_tint(&p, v).a >= 0.0);
    }
}
