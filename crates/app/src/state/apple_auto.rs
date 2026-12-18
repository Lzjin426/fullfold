//! iCloud 照片当前屏自动补图：真实窗口相交几何、停滚防抖状态与有界队列。
//!
//! 这里只做纯状态与几何判断（可由定向单测直接覆盖）；真正派发网络任务、写缓存和
//! 校验权限上下文由 `app/apple_auto.rs` 负责。自动请求只拉目标尺寸缩略图，且只在
//! 本地已确认云端、当前屏停滚稳定后，最多 2 个同时在途；失败/超时/系统取消不自动重试。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::apple_preview::ApplePreviewPhase;
use crate::ui::quiet_gallery_view::AppleTimelineLayout;
pub(crate) use super::apple_auto_visible::{apple_visible_cards, apple_visible_cards_for_timeline};

/// 停滚后的短停顿：约 400ms 内屏幕签名不变才允许自动发请求。
pub(crate) const APPLE_AUTO_SETTLE_DELAY: Duration = Duration::from_millis(400);
/// 自动网络缩略图请求的全局并发上限（严格不超过 2 个）。
pub(crate) const APPLE_AUTO_MAX_INFLIGHT: usize = 2;
/// 自动补图等待队列上限（只服务当前屏，超出的可见项等后续轮次）。
pub(crate) const APPLE_AUTO_QUEUE_CAP: usize = 96;
/// 单键可恢复失败的最大自动尝试次数；达到后保留手动重试入口，显式关闭省流量可重置。
pub(crate) const APPLE_AUTO_MAX_ATTEMPTS: u32 = 5;
/// 可恢复失败表上限，避免长会话跨屏积累无界。
pub(crate) const APPLE_AUTO_RETRY_CAP: usize = 256;
const APPLE_AUTO_RETRY_MAX_MS: u64 = 30_000;

/// 可恢复失败类别：与永久失败、云端占位完全分开。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleAutoFailureKind {
    Canceled,
    Busy,
    Timeout,
    InvalidData,
}

impl AppleAutoFailureKind {
    fn base_backoff_ms(self) -> u64 {
        match self {
            AppleAutoFailureKind::Canceled => 300,
            AppleAutoFailureKind::Busy => 500,
            AppleAutoFailureKind::InvalidData => 800,
            AppleAutoFailureKind::Timeout => 1_500,
        }
    }

    pub(crate) fn backoff_ms(self, attempt: u32) -> u64 {
        let shift = attempt.saturating_sub(1).min(6);
        self.base_backoff_ms()
            .saturating_mul(1u64 << shift)
            .min(APPLE_AUTO_RETRY_MAX_MS)
    }
}

/// 单键独立可重试状态：不写入永久 `failed`，不冒充云端。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleAutoRetry {
    pub(crate) attempts: u32,
    pub(crate) next_at_ms: u64,
    pub(crate) kind: AppleAutoFailureKind,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AppleAutoKey {
    pub(crate) local_id: String,
    pub(crate) px: u32,
}

impl AppleAutoKey {
    pub(crate) fn new(local_id: impl Into<String>, px: u32) -> Self {
        Self {
            local_id: local_id.into(),
            px,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleVisibleCard {
    pub(crate) flat_ix: usize,
    pub(crate) local_id: String,
    pub(crate) px: u32,
}

impl AppleVisibleCard {
    pub(crate) fn key(&self) -> AppleAutoKey {
        AppleAutoKey::new(self.local_id.clone(), self.px)
    }
}

/// 当前屏快照：布局键 + 真实滚动位置/视口高度 + 逐卡片相交的 Apple 静态照片。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleAutoScreen {
    pub(crate) layout_key: (u8, usize, u64, u32),
    pub(crate) scroll_top_bits: u32,
    pub(crate) viewport_h_bits: u32,
    pub(crate) cards: Vec<AppleVisibleCard>,
}

impl AppleAutoScreen {
    pub(crate) fn contains(&self, key: &AppleAutoKey) -> bool {
        self.cards.iter().any(|card| card.local_id == key.local_id && card.px == key.px)
    }
}

/// 单次观察结果：需要武装/继续停滚计时、已稳定可泵队列，或无需动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleAutoObserve {
    Idle,
    Waiting,
    Stable,
    ArmTimer { token: u64 },
}

#[derive(Clone, Debug)]
pub(crate) struct AppleAutoDispatch {
    pub(crate) key: AppleAutoKey,
    pub(crate) generation: u64,
    pub(crate) cancel: Arc<AtomicBool>,
}

/// 自动补图独立状态：与手动预览的 cancel/generation 完全分离。
pub(crate) struct AppleAutoState {
    pub(crate) queue: VecDeque<AppleAutoKey>,
    pub(crate) in_flight: HashMap<AppleAutoKey, (u64, Arc<AtomicBool>)>,
    /// 永久自动失败键（明确云端/本地永久错误）：不再自动重试，只留手动入口。
    pub(crate) failed: HashSet<AppleAutoKey>,
    /// 可恢复失败（超时/拥塞/系统取消）的独立重试状态与退避时间。
    pub(crate) retryable: HashMap<AppleAutoKey, AppleAutoRetry>,
    /// 拥塞时的全局冷却截止时间（毫秒），防止队列满回包导致连续风暴派发。
    pub(crate) global_backoff_until_ms: u64,
    pub(crate) screen: Option<AppleAutoScreen>,
    pub(crate) screen_stable: bool,
    pub(crate) settle_token: u64,
    pub(crate) timer_armed: bool,
    /// 跨换库保留的请求代次：旧库迟到回包绝不撞上新库新请求。
    pub(crate) next_generation: u64,
    /// 关闭省流量时不在图库页：下一次进入图库的首次观察立即稳定并补当前屏。
    force_next_observe: bool,
}

impl Default for AppleAutoState {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            in_flight: HashMap::new(),
            failed: HashSet::new(),
            retryable: HashMap::new(),
            global_backoff_until_ms: 0,
            screen: None,
            screen_stable: false,
            settle_token: 0,
            timer_armed: false,
            next_generation: 0,
            force_next_observe: false,
        }
    }
}

impl AppleAutoState {
    fn cancel_inflight_and_queue(&mut self) {
        for (_, (_, cancel)) in self.in_flight.drain() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.queue.clear();
    }

    /// 取消全部自动队列与在途任务（滚走 / 关闭 / 切库 / 权限变化 / 开启省流量）。
    /// 不触碰手动预览的取消开关；`failed` 保留，避免取消后自动循环。
    pub(crate) fn cancel_all(&mut self) {
        self.cancel_inflight_and_queue();
        self.screen = None;
        self.screen_stable = false;
        self.timer_armed = false;
        self.force_next_observe = false;
        self.settle_token = self.settle_token.wrapping_add(1);
    }

    /// 换库重置：撤销在途自动任务并清空失败记忆，代次保持不回退。
    pub(crate) fn reset_for_library(&mut self) {
        self.cancel_all();
        self.invalidate_failures();
    }

    /// 重扫 / 重入 / 手动刷新 / 清缓存 / 权限变化：失效自动永久失败与可恢复重试状态。
    pub(crate) fn invalidate_failures(&mut self) {
        self.failed.clear();
        self.retryable.clear();
        self.global_backoff_until_ms = 0;
    }

    /// 显式关闭省流量：重置退避与尝试次数，允许当前仍需要补图的键立即受控重试。
    pub(crate) fn allow_retries_now(&mut self, now_ms: u64) {
        for entry in self.retryable.values_mut() {
            entry.attempts = 0;
            entry.next_at_ms = now_ms;
        }
        self.global_backoff_until_ms = 0;
    }

    /// 记录本地缩略图超时 / 拥塞 / 取消后的可恢复状态（首次失败不直接变永久失败）。
    pub(crate) fn record_local_failure(
        &mut self,
        key: &AppleAutoKey,
        kind: AppleAutoFailureKind,
        now_ms: u64,
    ) -> Option<u64> {
        let attempts = self.retryable.get(key).map(|e| e.attempts).unwrap_or(0);
        let exhausted = attempts >= APPLE_AUTO_MAX_ATTEMPTS;
        let delay = kind.backoff_ms(attempts.max(1));
        let next_at_ms = if exhausted { u64::MAX } else { now_ms.saturating_add(delay) };
        self.ensure_retry_capacity(key);
        self.retryable.insert(
            key.clone(),
            AppleAutoRetry {
                attempts,
                next_at_ms,
                kind,
            },
        );
        if kind == AppleAutoFailureKind::Busy {
            let until = now_ms.saturating_add(delay);
            self.global_backoff_until_ms = self.global_backoff_until_ms.max(until);
        }
        (!exhausted).then_some(delay)
    }

    /// 记录自动请求的可恢复失败并推进指数退避；达最大次数后停止自动重试但保留手动入口。
    pub(crate) fn record_transient_failure(
        &mut self,
        key: &AppleAutoKey,
        kind: AppleAutoFailureKind,
        now_ms: u64,
    ) -> Option<u64> {
        let prev = self.retryable.get(key).map(|e| e.attempts).unwrap_or(0);
        let attempts = prev.saturating_add(1);
        let exhausted = attempts >= APPLE_AUTO_MAX_ATTEMPTS;
        let delay = kind.backoff_ms(attempts);
        let next_at_ms = if exhausted { u64::MAX } else { now_ms.saturating_add(delay) };
        self.ensure_retry_capacity(key);
        self.retryable.insert(
            key.clone(),
            AppleAutoRetry {
                attempts,
                next_at_ms,
                kind,
            },
        );
        if kind == AppleAutoFailureKind::Busy {
            let until = now_ms.saturating_add(delay);
            self.global_backoff_until_ms = self.global_backoff_until_ms.max(until);
        }
        (!exhausted).then_some(delay)
    }

    fn ensure_retry_capacity(&mut self, incoming: &AppleAutoKey) {
        if self.retryable.contains_key(incoming) || self.retryable.len() < APPLE_AUTO_RETRY_CAP {
            return;
        }
        if let Some(evict) = self.retryable.keys().next().cloned() {
            self.retryable.remove(&evict);
        }
    }

    pub(crate) fn retry_blocked(&self, key: &AppleAutoKey, now_ms: u64) -> bool {
        self.retryable.get(key).is_some_and(|entry| {
            entry.attempts >= APPLE_AUTO_MAX_ATTEMPTS || now_ms < entry.next_at_ms
        })
    }

    pub(crate) fn retry_entry(&self, key: &AppleAutoKey) -> Option<&AppleAutoRetry> {
        self.retryable.get(key)
    }

    pub(crate) fn retryable_len(&self) -> usize {
        self.retryable.len()
    }

    /// 最近一次可恢复重试到期前的等待毫秒；没有未来到期项返回 None。
    pub(crate) fn next_retry_delay_ms(&self, now_ms: u64) -> Option<u64> {
        let mut earliest: Option<u64> = None;
        for entry in self.retryable.values() {
            if entry.attempts >= APPLE_AUTO_MAX_ATTEMPTS {
                continue;
            }
            if entry.next_at_ms > now_ms {
                let wait = entry.next_at_ms - now_ms;
                earliest = Some(earliest.map_or(wait, |cur| cur.min(wait)));
            }
        }
        if self.global_backoff_until_ms > now_ms {
            let wait = self.global_backoff_until_ms - now_ms;
            earliest = Some(earliest.map_or(wait, |cur| cur.min(wait)));
        }
        earliest
    }

    /// 成功落地后清掉该资产所有尺寸的失败/重试记忆（不影响其它资产）。
    pub(crate) fn mark_success(&mut self, key: &AppleAutoKey) {
        self.failed.retain(|failed| failed.local_id != key.local_id);
        self.retryable.retain(|retry, _| retry.local_id != key.local_id);
    }

    /// 手动请求出场的资产：只撤销该资产的自动排队/在途，其他自动任务与手动任务不受影响。
    pub(crate) fn cancel_asset(&mut self, local_id: &str) {
        self.queue.retain(|key| key.local_id != local_id);
        let keys: Vec<AppleAutoKey> = self
            .in_flight
            .keys()
            .filter(|key| key.local_id == local_id)
            .cloned()
            .collect();
        for key in keys {
            if let Some((_, cancel)) = self.in_flight.remove(&key) {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// 同一资产一旦自动失败 / 超时 / 系统取消，任何尺寸都不再自动重试（换列表尺寸也不循环）。
    pub(crate) fn is_failed(&self, key: &AppleAutoKey) -> bool {
        self.failed.contains(key)
            || self
                .failed
                .iter()
                .any(|failed| failed.local_id == key.local_id)
    }

    pub(crate) fn mark_failed(&mut self, key: AppleAutoKey) {
        self.queue.retain(|queued| queued != &key);
        self.retryable.retain(|retry, _| retry.local_id != key.local_id);
        self.failed.insert(key);
    }

    /// 当前布局/滚动已与稳定屏不一致：撤销旧屏自动任务，等待下一次观察重新计时。
    pub(crate) fn invalidate_screen(&mut self) {
        self.cancel_inflight_and_queue();
        self.screen = None;
        self.screen_stable = false;
        self.timer_armed = false;
        self.settle_token = self.settle_token.wrapping_add(1);
    }

    /// 记录一次渲染观察到的真实屏幕：变化即撤销旧任务并重新计时；相同屏只在稳定后返回 Stable。
    pub(crate) fn observe(
        &mut self,
        screen: Option<AppleAutoScreen>,
        enabled: bool,
        allowed: bool,
    ) -> AppleAutoObserve {
        if !enabled || !allowed || screen.is_none() {
            let had_state = self.screen.is_some()
                || self.screen_stable
                || self.timer_armed
                || !self.queue.is_empty()
                || !self.in_flight.is_empty();
            if had_state {
                self.cancel_all();
            } else {
                self.screen_stable = false;
                self.timer_armed = false;
            }
            return AppleAutoObserve::Idle;
        }
        let screen = screen.expect("checked some");
        if self.force_next_observe {
            // 关闭省流量后的首次观察：跳过 400ms 停滚防抖，立即按真实视口稳定并补图。
            self.force_next_observe = false;
            self.cancel_inflight_and_queue();
            self.settle_token = self.settle_token.wrapping_add(1);
            self.timer_armed = false;
            let empty = screen.cards.is_empty();
            self.screen = Some(screen);
            if empty {
                self.screen_stable = false;
                return AppleAutoObserve::Idle;
            }
            self.screen_stable = true;
            return AppleAutoObserve::Stable;
        }
        if self.screen.as_ref() == Some(&screen) {
            if screen.cards.is_empty() {
                self.timer_armed = false;
                return AppleAutoObserve::Idle;
            }
            if self.screen_stable {
                return AppleAutoObserve::Stable;
            }
            if self.timer_armed {
                return AppleAutoObserve::Waiting;
            }
            self.settle_token = self.settle_token.wrapping_add(1);
            self.timer_armed = true;
            return AppleAutoObserve::ArmTimer {
                token: self.settle_token,
            };
        }
        // 屏幕签名变化（含快速滚过、布局/切视图）：先撤销旧任务，防旧屏派发。
        self.cancel_inflight_and_queue();
        self.screen_stable = false;
        self.settle_token = self.settle_token.wrapping_add(1);
        let empty = screen.cards.is_empty();
        self.screen = Some(screen);
        if empty {
            self.timer_armed = false;
            return AppleAutoObserve::Idle;
        }
        self.timer_armed = true;
        AppleAutoObserve::ArmTimer {
            token: self.settle_token,
        }
    }

    /// 关闭省流量 / 主动刷新当前屏：立即按当前时间线视口稳定并允许派发。
    ///
    /// 仍完全遵守 enabled / allowed / 空屏边界；返回是否可立即泵队列。
    pub(crate) fn force_observe(
        &mut self,
        screen: Option<AppleAutoScreen>,
        enabled: bool,
        allowed: bool,
    ) -> bool {
        self.cancel_inflight_and_queue();
        self.screen_stable = false;
        self.timer_armed = false;
        self.settle_token = self.settle_token.wrapping_add(1);
        if !enabled {
            self.screen = None;
            self.force_next_observe = false;
            return false;
        }
        if !allowed {
            self.screen = None;
            self.force_next_observe = true;
            return false;
        }
        let Some(screen) = screen else {
            self.screen = None;
            self.force_next_observe = true;
            return false;
        };
        self.force_next_observe = false;
        let empty = screen.cards.is_empty();
        self.screen = Some(screen);
        if empty {
            return false;
        }
        self.screen_stable = true;
        true
    }

    /// 停滚计时到期：重核当前布局/滚动快照与观察时的屏幕完全一致才标记稳定。
    pub(crate) fn after_settle(
        &mut self,
        token: u64,
        current_screen: Option<AppleAutoScreen>,
        enabled: bool,
        allowed: bool,
    ) -> bool {
        if token != self.settle_token {
            return false;
        }
        self.timer_armed = false;
        if !enabled || !allowed {
            self.cancel_all();
            return false;
        }
        let Some(expected) = self.screen.as_ref() else {
            return false;
        };
        if current_screen.as_ref() != Some(expected) {
            self.invalidate_screen();
            return false;
        }
        self.screen_stable = true;
        true
    }

    /// 仅当前屏且已稳定、未处于失败/退避状态的键才允许入队。
    pub(crate) fn enqueue(&mut self, key: &AppleAutoKey) -> bool {
        self.enqueue_at(key, u64::MAX)
    }

    pub(crate) fn enqueue_at(&mut self, key: &AppleAutoKey, now_ms: u64) -> bool {
        if !self.screen_stable {
            return false;
        }
        let Some(screen) = self.screen.as_ref() else {
            return false;
        };
        if self.queue.len() >= APPLE_AUTO_QUEUE_CAP
            || !screen.contains(key)
            || self.is_failed(key)
            || self.in_flight.contains_key(key)
            || self.queue.contains(key)
            || self.retry_blocked(key, now_ms)
        {
            return false;
        }
        self.queue.push_back(key.clone());
        true
    }

    /// 队列只保留当前屏仍需处理的键（调用方已筛掉不再符合条件的项）。
    pub(crate) fn retain_queue(&mut self, keys: &HashSet<AppleAutoKey>) {
        self.queue.retain(|key| keys.contains(key));
    }

    /// 取出可派发的自动请求：未停稳/全局冷却中不派发；严格不超过 2 个同时在途。
    pub(crate) fn take_dispatch(&mut self) -> Vec<AppleAutoDispatch> {
        self.take_dispatch_at(u64::MAX)
    }

    pub(crate) fn take_dispatch_at(&mut self, now_ms: u64) -> Vec<AppleAutoDispatch> {
        if !self.screen_stable || self.global_backoff_until_ms > now_ms {
            return Vec::new();
        }
        let Some(screen) = self.screen.as_ref() else {
            return Vec::new();
        };
        let visible: HashSet<AppleAutoKey> = screen.cards.iter().map(|card| card.key()).collect();
        self.queue.retain(|key| visible.contains(key));
        let mut out = Vec::new();
        while self.in_flight.len() < APPLE_AUTO_MAX_INFLIGHT {
            let Some(key) = self.queue.pop_front() else {
                break;
            };
            if self.failed.contains(&key)
                || self.in_flight.contains_key(&key)
                || !visible.contains(&key)
                || self.retry_blocked(&key, now_ms)
            {
                continue;
            }
            self.next_generation = self.next_generation.wrapping_add(1);
            let generation = self.next_generation;
            let cancel = Arc::new(AtomicBool::new(false));
            self.in_flight.insert(key.clone(), (generation, cancel.clone()));
            out.push(AppleAutoDispatch {
                key,
                generation,
                cancel,
            });
        }
        out
    }

    /// 某资产指定尺寸是否正在自动队列 / 在途（卡片据此显示加载而不是云端可点）。
    pub(crate) fn pending_for(&self, local_id: &str, px: u32) -> bool {
        self.queue
            .iter()
            .any(|key| key.local_id == local_id && key.px == px)
            || self
                .in_flight
                .keys()
                .any(|key| key.local_id == local_id && key.px == px)
    }

    /// 同代且仍在途的回包才受理；滚走/取消/手动避让后迟到的旧回包一律返回 false。
    pub(crate) fn finish_request(&mut self, key: &AppleAutoKey, generation: u64) -> bool {
        if self
            .in_flight
            .get(key)
            .map(|(current, _)| *current)
            != Some(generation)
        {
            return false;
        }
        self.in_flight.remove(key);
        true
    }
}

/// 与渲染同口径的布局键（视图模式 × 排列 + 行数 + 布局代次 + 可用宽度位）。
pub(crate) fn apple_auto_screen_layout_key(
    layout: &AppleTimelineLayout,
    layout_builds: u64,
    date_mode_index: u8,
    layout_mode: crate::ui::quiet_gallery_view::AppleLayoutMode,
) -> (u8, usize, u64, u32) {
    let layout_index = match layout_mode {
        crate::ui::quiet_gallery_view::AppleLayoutMode::Justified => 0u8,
        crate::ui::quiet_gallery_view::AppleLayoutMode::Masonry => 1,
        crate::ui::quiet_gallery_view::AppleLayoutMode::Square => 2,
    };
    (
        date_mode_index.saturating_mul(3).saturating_add(layout_index),
        layout.rows.len(),
        layout_builds,
        layout.avail_w.to_bits(),
    )
}

/// 单张当前屏卡片的自动处理决策（纯函数，便于回归“本地命中不联网 / 手动避让”）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleAutoCardDecision {
    Ignore,
    Enqueue,
    /// 已有成功高清预览落盘：只走本地派生小图，不联网。
    DeriveFromPreview,
}

pub(crate) fn apple_auto_card_decision(
    has_memory_thumb: bool,
    confirmed_cloud: bool,
    auto_failed: bool,
    manual_phase: Option<&ApplePreviewPhase>,
) -> AppleAutoCardDecision {
    apple_auto_card_decision_ex(
        has_memory_thumb,
        confirmed_cloud,
        auto_failed,
        false,
        false,
        false,
        manual_phase,
    )
}

/// 当前屏卡片完整决策：已确认云端或本地可恢复失败均可受控自动补图；
/// 永久失败、退避中、本地已有图与手动请求在场都让路。
#[allow(clippy::too_many_arguments)]
pub(crate) fn apple_auto_card_decision_ex(
    has_memory_thumb: bool,
    confirmed_cloud: bool,
    auto_failed: bool,
    local_permanent_failed: bool,
    local_retryable: bool,
    retry_blocked: bool,
    manual_phase: Option<&ApplePreviewPhase>,
) -> AppleAutoCardDecision {
    if has_memory_thumb || auto_failed || local_permanent_failed {
        return AppleAutoCardDecision::Ignore;
    }
    match manual_phase {
        Some(ApplePreviewPhase::Ready(_)) => return AppleAutoCardDecision::DeriveFromPreview,
        Some(
            ApplePreviewPhase::Loading
            | ApplePreviewPhase::CloudOnly
            | ApplePreviewPhase::Failed(_)
            | ApplePreviewPhase::Canceled,
        ) => return AppleAutoCardDecision::Ignore,
        Some(ApplePreviewPhase::Idle) | None => {}
    }
    if retry_blocked {
        return AppleAutoCardDecision::Ignore;
    }
    if confirmed_cloud || local_retryable {
        AppleAutoCardDecision::Enqueue
    } else {
        AppleAutoCardDecision::Ignore
    }
}

impl super::quiet::ApplePhotosState {
    /// 取消全部自动补图队列与在途任务（不影响手动预览 / 视频请求）。
    pub(crate) fn cancel_auto_requests(&mut self) {
        self.auto.cancel_all();
        self.auto_retry_token = self.auto_retry_token.wrapping_add(1);
        self.auto_retry_armed_until_ms = 0;
    }

    /// 重扫 / 重入 / 手动刷新 / 清缓存 / 权限变化：失效自动永久失败与可恢复重试状态。
    pub(crate) fn invalidate_auto_failures(&mut self) {
        self.auto.invalidate_failures();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/apple_auto_tests.rs"]
mod tests;
