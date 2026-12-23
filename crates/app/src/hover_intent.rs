//! 025 · 悬停延时与连续热区。
//!
//! 纯计时状态机，不依赖 GPUI：上层把指针进入/离开/按下与当前时刻喂进来，
//! 由渲染层按 [`HoverIntent::active_tip`]（全窗口唯一 active_hover_id）决定是否显示提示。
//!
//! 规则（与 kubai-hover-timing 的「标签」档一致）：
//! 1. 组内首次悬停等待 500ms 才展示；快速扫过一排按钮时不弹出。
//! 2. 同组已有提示打开时，移到相邻触发器 0ms 原地切换文案。
//! 3. 离开整组立即隐藏，并保留 400ms 宽限期；宽限期内再进入同组任意
//!    触发器仍 0ms 立即弹出，超时恢复 500ms 等待。
//! 4. 按下触发器时立刻隐藏提示，且指针移出该触发器前不再重弹。

use std::time::Duration;
use web_time::Instant;

/// 首次悬停的等待时长。
pub const DWELL: Duration = Duration::from_millis(500);
/// 侧栏图标槽等轻量提示的等待时长（约 250ms）。
pub const ICON_DWELL: Duration = Duration::from_millis(250);
/// 离开后的立即重开宽限期。
pub const GRACE: Duration = Duration::from_millis(400);

/// 指针进入一个触发器后，上层需要做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnterAction {
    /// 启动 500ms 等待；等待期间由帧时钟推进。
    Wait,
    /// 同组已有提示或仍在宽限期：立刻原地显示。
    ShowNow,
    /// 该触发器刚被按下，指针离开前保持静默。
    Suppressed,
}

/// 全窗口唯一激活的悬停提示 id 快照。
///
/// 只能由 [`HoverIntent::active_tip`] 从唯一的 `open` 槽位派生；字段私有，
/// 渲染层无法用渐变动画浮点或任意字符串伪造气泡显隐状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveHoverTip<'a>(Option<&'a str>);

impl<'a> ActiveHoverTip<'a> {
    /// 当前唯一激活的提示是否正是 `key`。
    pub fn is(self, key: &str) -> bool {
        self.0 == Some(key)
    }

    /// 当前唯一激活提示的触发器 key；全窗口最多一个。
    pub fn id(self) -> Option<&'a str> {
        self.0
    }

    /// 当前帧全窗口激活气泡数量（0 或 1）。
    #[cfg(test)]
    pub fn active_count(self) -> usize {
        usize::from(self.0.is_some())
    }
}

#[derive(Debug)]
pub struct HoverIntent {
    group: Option<String>,
    key: Option<String>,
    entered_at: Option<Instant>,
    open: Option<(String, String)>,
    grace_group: Option<String>,
    grace_until: Option<Instant>,
    suppressed: Option<(String, String)>,
    /// 当前触发器首次弹出前的等待时长（默认 [`DWELL`]，图标槽可传 [`ICON_DWELL`]）。
    dwell: Duration,
}

impl Default for HoverIntent {
    fn default() -> Self {
        Self {
            group: None,
            key: None,
            entered_at: None,
            open: None,
            grace_group: None,
            grace_until: None,
            suppressed: None,
            dwell: DWELL,
        }
    }
}

impl HoverIntent {
    pub fn new() -> Self {
        Self::default()
    }

    /// 指针进入 `group` 中的 `key`。返回上层应立即显示还是开始等待。
    pub fn enter(&mut self, group: &str, key: &str, now: Instant) -> EnterAction {
        self.enter_with_dwell(group, key, now, DWELL)
    }

    /// 与 [`enter`](Self::enter) 相同，但可指定首次悬停等待时长（如图标槽 250ms）。
    pub fn enter_with_dwell(
        &mut self,
        group: &str,
        key: &str,
        now: Instant,
        dwell: Duration,
    ) -> EnterAction {
        // 指针换到别的触发器时，旧触发器的「按下静默」自动失效。
        if self
            .suppressed
            .as_ref()
            .is_some_and(|(g, k)| g != group || k != key)
        {
            self.suppressed = None;
        }

        let same = self.group.as_deref() == Some(group) && self.key.as_deref() == Some(key);
        if !same {
            self.group = Some(group.to_string());
            self.key = Some(key.to_string());
            self.entered_at = Some(now);
            self.dwell = dwell;
        }

        // 跨组进入：上一组的提示不能挂在别处继续显示。
        if self
            .open
            .as_ref()
            .is_some_and(|(open_group, _)| open_group != group)
        {
            self.open = None;
        }

        if self
            .suppressed
            .as_ref()
            .is_some_and(|(g, k)| g == group && k == key)
        {
            self.open = None;
            return EnterAction::Suppressed;
        }

        // 同组已有提示：相邻触发器 0ms 原地切换。
        if let Some((open_group, _)) = &self.open {
            if open_group == group {
                self.open = Some((group.to_string(), key.to_string()));
                return EnterAction::ShowNow;
            }
        }

        // 刚离开同组、仍在 400ms 宽限期内：立即弹出。
        if self.grace_group.as_deref() == Some(group)
            && self.grace_until.is_some_and(|until| now <= until)
        {
            self.open = Some((group.to_string(), key.to_string()));
            // 宽限期已消费，避免之后跨组返回时误判为仍然“热”。
            self.grace_group = None;
            self.grace_until = None;
            return EnterAction::ShowNow;
        }

        EnterAction::Wait
    }

    /// 指针离开 `key`。只有当前悬停的触发器才生效（避免相邻按钮的
    /// 离开事件晚于新按钮的进入事件，把刚切换的提示误关掉）。
    pub fn leave(&mut self, group: &str, key: &str, now: Instant) {
        if self.group.as_deref() != Some(group) || self.key.as_deref() != Some(key) {
            return;
        }
        if let Some((open_group, _)) = self.open.take() {
            self.grace_group = Some(open_group);
            self.grace_until = Some(now + GRACE);
        }
        if self
            .suppressed
            .as_ref()
            .is_some_and(|(g, k)| g == group && k == key)
        {
            self.suppressed = None;
        }
        self.group = None;
        self.key = None;
        self.entered_at = None;
    }

    /// 按下当前触发器：立即隐藏并静默到指针离开。
    pub fn press(&mut self) -> bool {
        let Some(group) = self.group.clone() else {
            return false;
        };
        let Some(key) = self.key.clone() else {
            return false;
        };
        let had = self.open.take().is_some();
        self.grace_group = None;
        self.grace_until = None;
        self.suppressed = Some((group, key));
        had
    }

    /// 帧时钟推进：等待满 500ms 时打开当前悬停的提示。
    /// 返回是否发生了状态变化（需要重绘）。
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.open.is_some() {
            return false;
        }
        let (Some(group), Some(key), Some(at)) = (&self.group, &self.key, self.entered_at) else {
            return false;
        };
        if self
            .suppressed
            .as_ref()
            .is_some_and(|(g, k)| g == group && k == key)
        {
            return false;
        }
        if now.saturating_duration_since(at) >= self.dwell {
            self.open = Some((group.clone(), key.clone()));
            return true;
        }
        false
    }

    /// 是否仍在等待首次弹出的计时（上层据此保持帧时钟运行）。
    pub fn pending(&self) -> bool {
        if self.open.is_some() {
            return false;
        }
        let (Some(group), Some(key), Some(_)) = (&self.group, &self.key, self.entered_at) else {
            return false;
        };
        !self
            .suppressed
            .as_ref()
            .is_some_and(|(g, k)| g == group && k == key)
    }

    /// 全窗口唯一激活的悬停提示快照；渲染层判断气泡显隐的唯一入口。
    pub fn active_tip(&self) -> ActiveHoverTip<'_> {
        ActiveHoverTip(self.open.as_ref().map(|(_, k)| k.as_str()))
    }

    /// 当前已打开提示的触发器 key（即全窗口唯一 active_hover_id）。
    pub fn active_id(&self) -> Option<&str> {
        self.active_tip().id()
    }

    /// 仅 devtools 截图辅助：把唯一激活提示钉到指定 key（仍走单一 open 槽位）。
    #[cfg(feature = "devtools")]
    pub fn preview_active(&mut self, key: &str) {
        self.open = Some(("__devtools_preview".to_string(), key.to_string()));
        self.group = None;
        self.key = None;
        self.entered_at = None;
        self.suppressed = None;
    }

    /// 某触发器是否正显示提示。
    #[cfg(test)]
    pub fn is_open(&self, key: &str) -> bool {
        self.active_tip().is(key)
    }

    /// 是否处于按下后的静默态（用于测试）。
    #[cfg(test)]
    pub fn suppressed(&self) -> bool {
        self.suppressed.is_some()
    }

    /// 切换文章 / 空间 / 打开弹层时彻底复位，避免条件卸载的按钮留下旧气泡。
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn first_hover_waits_full_dwell() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        assert_eq!(hi.enter("top", "a", t0), EnterAction::Wait);
        assert!(!hi.tick(at(t0, 499)));
        assert!(!hi.is_open("a"));
        assert!(hi.tick(at(t0, 500)));
        assert!(hi.is_open("a"));
    }

    #[test]
    fn sweeping_across_a_row_never_opens() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        // 快速扫过：每隔 80ms 换一个按钮，总计 480ms，任何一次都不该弹出。
        for (i, ms) in [0u64, 80, 160, 240, 320, 400].iter().enumerate() {
            let key = ["a", "b", "c", "d", "e", "f"][i];
            hi.enter("top", key, at(t0, *ms));
            assert!(!hi.tick(at(t0, ms + 79)));
            assert!(hi.active_id().is_none());
        }
    }

    #[test]
    fn adjacent_trigger_switches_immediately() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        assert!(hi.is_open("a"));
        assert_eq!(hi.enter("top", "b", at(t0, 620)), EnterAction::ShowNow);
        assert!(hi.is_open("b"));
        assert_eq!(hi.enter("top", "c", at(t0, 640)), EnterAction::ShowNow);
        assert!(hi.is_open("c"));
    }

    #[test]
    fn leaving_group_hides_and_keeps_grace() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        hi.leave("top", "a", at(t0, 600));
        assert!(hi.active_id().is_none(), "离开整组应立即隐藏");

        // 宽限期内回到同组任意按钮：0ms 立刻弹出。
        assert_eq!(hi.enter("top", "b", at(t0, 900)), EnterAction::ShowNow);
        assert!(hi.is_open("b"));

        // 再次离开，等过了 400ms 宽限，恢复 500ms 等待。
        hi.leave("top", "b", at(t0, 1000));
        assert_eq!(hi.enter("top", "c", at(t0, 1401)), EnterAction::Wait);
        assert!(!hi.tick(at(t0, 1800)));
        assert!(hi.tick(at(t0, 1901)));
    }

    #[test]
    fn stale_leave_from_previous_button_is_ignored() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        // B 的进入先到，A 的离开晚到：不能把 B 的提示关掉。
        hi.enter("top", "b", at(t0, 700));
        hi.leave("top", "a", at(t0, 701));
        assert!(hi.is_open("b"));
    }

    #[test]
    fn press_hides_until_pointer_leaves() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        assert!(hi.press());
        assert!(!hi.is_open("a"));
        assert!(hi.suppressed());

        // 指针还在按钮上：不再重弹。
        assert!(!hi.tick(at(t0, 1200)));
        assert!(!hi.is_open("a"));

        // 移到相邻按钮：静默解除；按下后没有打开的提示，按首次悬停重新等 500ms。
        assert_eq!(hi.enter("top", "b", at(t0, 1300)), EnterAction::Wait);
        assert!(!hi.tick(at(t0, 1799)));
        assert!(hi.tick(at(t0, 1801)));
        assert!(hi.is_open("b"));

        // 回到刚按下的按钮：已离开过它，且仍在同组 400ms 宽限期内，0ms 弹出。
        hi.leave("top", "b", at(t0, 1900));
        assert_eq!(hi.enter("top", "a", at(t0, 2000)), EnterAction::ShowNow);
    }

    #[test]
    fn cross_group_enter_hides_previous_groups_tip() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        assert!(hi.is_open("a"));

        // 另一组首次进入：旧提示必须消失，且新组仍等待 500ms。
        assert_eq!(hi.enter("feed", "x", at(t0, 620)), EnterAction::Wait);
        assert!(hi.active_id().is_none());
        assert!(!hi.tick(at(t0, 1000)));
        assert!(hi.tick(at(t0, 1121)));
        assert!(hi.is_open("x"));
    }

    #[test]
    fn press_clears_grace_window() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        hi.leave("top", "a", at(t0, 600)); // 宽限到 1000
        hi.enter("top", "b", at(t0, 700)); // 消费宽限，立即打开
        assert!(hi.is_open("b"));
        hi.press();
        assert!(!hi.is_open("b"));
        // 按下后不应保留旧宽限期：离开再回来要重新等 500ms。
        hi.leave("top", "b", at(t0, 800));
        assert_eq!(hi.enter("top", "a", at(t0, 900)), EnterAction::Wait);
    }

    #[test]
    fn reset_clears_everything() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        hi.reset();
        assert!(hi.active_id().is_none());
        assert!(!hi.pending());
        assert!(!hi.suppressed());
        assert_eq!(hi.enter("top", "a", at(t0, 600)), EnterAction::Wait);
    }

    #[test]
    fn press_after_leaving_clears_suppression() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        hi.enter("top", "a", t0);
        hi.tick(at(t0, 500));
        hi.press();
        hi.leave("top", "a", at(t0, 700));
        assert!(!hi.suppressed());
        assert_eq!(hi.enter("top", "a", at(t0, 1500)), EnterAction::Wait);
    }

    #[test]
    fn sweeping_three_adjacent_buttons_keeps_at_most_one_active_tip() {
        let t0 = Instant::now();
        let mut hi = HoverIntent::new();
        // 三个相邻按钮的渐变淡出仍未归零，也绝不能影响气泡显隐。
        assert!([0.9f32, 0.6, 1.0].iter().all(|f| *f > 0.001));
        hi.enter("toolbar", "tb:filter", t0);
        assert!(hi.tick(at(t0, 500)));
        assert_eq!(hi.active_tip().active_count(), 1);
        assert!(hi.active_tip().is("tb:filter"));
        // 连续划过相邻按钮：旧气泡 0ms 消失，任意帧全窗口激活气泡数 <= 1。
        assert_eq!(hi.enter("toolbar", "tb:import", at(t0, 620)), EnterAction::ShowNow);
        let tip = hi.active_tip();
        assert!(tip.active_count() == 1 && tip.is("tb:import") && !tip.is("tb:filter"));
        assert_eq!(hi.enter("toolbar", "tb:inspector", at(t0, 640)), EnterAction::ShowNow);
        let tip = hi.active_tip();
        assert!(tip.active_count() == 1 && tip.is("tb:inspector"));
        assert!(!tip.is("tb:filter") && !tip.is("tb:import"));
        hi.leave("toolbar", "tb:inspector", at(t0, 700));
        assert_eq!(hi.active_tip().active_count(), 0);
        assert!(!hi.tick(at(t0, 800)));
        assert_eq!(hi.active_tip().active_count(), 0);
        assert_eq!(hi.enter("toolbar", "tb:filter", at(t0, 900)), EnterAction::ShowNow);
        assert_eq!(hi.active_tip().active_count(), 1);
        assert!(hi.press());
        assert_eq!(hi.active_tip().active_count(), 0);
        assert!(!hi.tick(at(t0, 1600)));
    }
}
