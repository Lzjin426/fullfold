//! Apple / iCloud 照片当前屏自动补图：真实窗口相交几何、停滚防抖状态与有界队列。
//!
//! 这里只做纯状态与几何判断（可由定向单测直接覆盖）；真正派发网络任务、写缓存和
//! 校验权限上下文由 `app/apple_auto.rs` 负责。自动请求只拉目标尺寸缩略图，且只在
//! 本地已确认云端、当前屏停滚稳定后，最多 2 个同时在途；失败/超时/系统取消不自动重试。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::{Pixels, Size};
use fullfold_core::quiet_gallery::QuietImage;

use super::apple_preview::ApplePreviewPhase;
use crate::masonry::owner_band;
use crate::ui::quiet_gallery_view::{QuietCardPos, QuietFlatRow};

/// 停滚后的短停顿：约 400ms 内屏幕签名不变才允许自动发请求。
pub(crate) const APPLE_AUTO_SETTLE_DELAY: Duration = Duration::from_millis(400);
/// 自动网络缩略图请求的全局并发上限（严格不超过 2 个）。
pub(crate) const APPLE_AUTO_MAX_INFLIGHT: usize = 2;
/// 布局层卡片高度上限（与 `ui/quiet_gallery/layout.rs` 的 1200 夹取同口径）。
/// 瀑布流长图可跨带，因此查可见卡片时必须回看足够多的前序带。
const MASONRY_CARD_MAX_H: f32 = 1200.0;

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
    /// 自动请求失败 / 超时 / 系统取消过的键：不再自动重试，只留手动点云朵或失败按钮。
    pub(crate) failed: HashSet<AppleAutoKey>,
    pub(crate) screen: Option<AppleAutoScreen>,
    pub(crate) screen_stable: bool,
    pub(crate) settle_token: u64,
    pub(crate) timer_armed: bool,
    /// 跨换库保留的请求代次：旧库迟到回包绝不撞上新库新请求。
    pub(crate) next_generation: u64,
}

impl Default for AppleAutoState {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            in_flight: HashMap::new(),
            failed: HashSet::new(),
            screen: None,
            screen_stable: false,
            settle_token: 0,
            timer_armed: false,
            next_generation: 0,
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
        self.settle_token = self.settle_token.wrapping_add(1);
    }

    /// 换库重置：撤销在途自动任务并清空失败记忆，代次保持不回退。
    pub(crate) fn reset_for_library(&mut self) {
        self.cancel_all();
        self.failed.clear();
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

    /// 仅当前屏且已稳定的键才允许入队；重复键、在途、失败、非当前屏一律拒绝。
    pub(crate) fn enqueue(&mut self, key: &AppleAutoKey) -> bool {
        if !self.screen_stable {
            return false;
        }
        let Some(screen) = self.screen.as_ref() else {
            return false;
        };
        if !screen.contains(key)
            || self.failed.contains(key)
            || self.in_flight.contains_key(key)
            || self.queue.contains(key)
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

    /// 取出可派发的自动请求：未停稳不派发；严格不超过 2 个同时在途；每项独立取消对象。
    pub(crate) fn take_dispatch(&mut self) -> Vec<AppleAutoDispatch> {
        if !self.screen_stable {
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
    if has_memory_thumb || auto_failed {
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
    if confirmed_cloud {
        AppleAutoCardDecision::Enqueue
    } else {
        AppleAutoCardDecision::Ignore
    }
}

fn push_visible_image(
    out: &mut Vec<AppleVisibleCard>,
    flat: &[QuietImage],
    flat_ix: usize,
    px: u32,
) {
    let Some(image) = flat.get(flat_ix) else {
        return;
    };
    if image.is_apple_photo() && !image.is_video {
        out.push(AppleVisibleCard {
            flat_ix,
            local_id: image.source_id.clone(),
            px,
        });
    }
}

/// 按与虚拟列表同一套实际排版几何，算出真正与窗口视口相交的 Apple 静态卡片。
///
/// - 瀑布流逐卡片检查矩形 `[card.y, card.y + card.h)` 与 `[top, bottom)` 相交，
///   并回看足够多的前序带，避免漏掉从上一带伸入屏内的长图；
/// - 行 / 列表模式按真实行高公式逐行相交，不把预取项或回调缓冲行当可见；
/// - 仅返回 Apple 静态照片；普通外部目录图片不会进入自动补图队列。
pub(crate) fn apple_visible_cards(
    flat: &[QuietImage],
    layout_key: (u8, usize, u64, u32),
    bands: &[Vec<QuietCardPos>],
    rows: &[QuietFlatRow],
    row_sizes: &[Size<Pixels>],
    row_card_h: f32,
    scroll_top: f32,
    viewport_h: f32,
) -> Vec<AppleVisibleCard> {
    if flat.is_empty()
        || viewport_h <= 0.0
        || !scroll_top.is_finite()
        || !viewport_h.is_finite()
    {
        return Vec::new();
    }
    let top = if scroll_top <= 0.0 { 0.0 } else { scroll_top };
    let bottom = top + viewport_h;
    let (mode, cols) = (layout_key.0, layout_key.1);
    let mut out = Vec::new();
    if mode == 0 {
        let band_h = crate::MASONRY_BAND.max(1.0);
        // 与渲染期同一裁决：跨带卡片只在 owner_band 归属的那个带里产出一次。
        let first_visible_band = (top / band_h).floor() as usize;
        let lookback = ((top - MASONRY_CARD_MAX_H).max(0.0) / band_h).floor() as usize;
        let start_band = lookback.saturating_sub(1);
        let end_band = ((bottom / band_h).ceil() as usize)
            .saturating_add(1)
            .min(bands.len());
        for band_ix in start_band..end_band {
            let Some(band) = bands.get(band_ix) else {
                continue;
            };
            for card in band {
                if owner_band(card.y, card.h, first_visible_band) != Some(band_ix) {
                    continue;
                }
                if card.y < bottom && card.y + card.h > top {
                    push_visible_image(&mut out, flat, card.ix, 512);
                }
            }
        }
        out.sort_by_key(|card| card.flat_ix);
        return out;
    }
    let cols = cols.max(1);
    let Some(top_safe) = row_sizes.first().map(|size| size.height.as_f32()) else {
        return Vec::new();
    };
    let Some(row_step) = row_sizes.get(1).map(|size| size.height.as_f32()) else {
        return Vec::new();
    };
    if row_step <= 0.0 || row_card_h <= 0.0 || rows.len() < 2 {
        return Vec::new();
    }
    let data_rows = rows.len().saturating_sub(2);
    if data_rows == 0 {
        return Vec::new();
    }
    let px = if mode >= 2 { 256 } else { 512 };
    let first_d = if top <= top_safe {
        0
    } else {
        ((top - top_safe) / row_step).floor() as usize
    };
    let end_d = if bottom <= top_safe {
        0
    } else {
        (((bottom - top_safe) / row_step).ceil() as usize).min(data_rows)
    };
    for data_ix in first_d..end_d {
        let Some(row) = rows.get(data_ix + 1) else {
            continue;
        };
        if row.start == usize::MAX {
            continue;
        }
        let y = top_safe + data_ix as f32 * row_step;
        if !(y < bottom && y + row_card_h > top) {
            continue;
        }
        for offset in 0..cols {
            let flat_ix = row.start.saturating_add(offset);
            if flat_ix >= flat.len() {
                break;
            }
            push_visible_image(&mut out, flat, flat_ix, px);
        }
    }
    out
}

impl super::quiet::ApplePhotosState {
    /// 取消全部自动补图队列与在途任务（不影响手动预览 / 视频请求）。
    pub(crate) fn cancel_auto_requests(&mut self) {
        self.auto.cancel_all();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/apple_auto_tests.rs"]
mod tests;
