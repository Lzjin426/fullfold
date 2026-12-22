//! Quiet 缩略图排队与派发：当前可见按渲染顺序 FIFO、预取排后、两者皆有界。
//!
//! 方法拆在独立模块只为遵守单文件体量红线；结构字段仍在 `mod.rs`。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    QUIET_THUMB_INFLIGHT, QUIET_THUMB_PINNED, QUIET_THUMB_QUEUE_CAP, QUIET_THUMB_VISIBLE_BACKLOG_CAP,
    QUIET_THUMB_VISIBLE_CAP, QuietThumbCache, QuietThumbPriority,
};

impl QuietThumbCache {
    /// 只读查询、不刷新 LRU 顺序：供可见缩略图保护区按当前视口精确登记。
    pub(crate) fn peek(&self, key: &(PathBuf, u32)) -> Option<PathBuf> {
        self.entries.get(key).cloned()
    }

    /// 取消平铺下标落在窗口外的排队请求（在途任务与固定请求不受影响）。
    pub(crate) fn cancel_outside(&mut self, from: usize, to: usize) {
        if !self.queue.is_empty() {
            self.queue
                .retain(|(_, _, ix)| *ix == QUIET_THUMB_PINNED || (*ix >= from && *ix < to));
        }
        if !self.visible_backlog.is_empty() {
            self.visible_backlog
                .retain(|(_, _, ix)| *ix >= from && *ix < to);
        }
        self.prune_visible_queued();
        self.promote_visible_backlog();
    }

    /// 只保留指定平铺下标集合内的排队项（时间线平铺顺序与视觉日期顺序不一致时比区间更精确）。
    pub(crate) fn retain_flat_indices(&mut self, allowed: &HashSet<usize>) {
        if !self.queue.is_empty() {
            self.queue.retain(|(_, _, ix)| {
                *ix == QUIET_THUMB_PINNED || allowed.contains(ix)
            });
        }
        if !self.visible_backlog.is_empty() {
            self.visible_backlog.retain(|(_, _, ix)| allowed.contains(ix));
        }
        self.prune_visible_queued();
        self.promote_visible_backlog();
    }

    /// 去掉已不在队列中的可见标记（直接清队列 / 换窗保留后保持标记与队列一致）。
    fn prune_visible_queued(&mut self) {
        if self.visible_queued.is_empty() {
            return;
        }
        let queue_snapshot: HashSet<(PathBuf, u32)> = self
            .queue
            .iter()
            .map(|(source, px, _)| (source.clone(), *px))
            .collect();
        self.visible_queued.retain(|key| queue_snapshot.contains(key));
    }

    /// 队首连续可见段的长度（可见段永远排在预取段之前）。
    pub(crate) fn visible_queue_len(&self) -> usize {
        self.queue
            .iter()
            .take_while(|(source, px, _)| self.visible_queued.contains(&(source.clone(), *px)))
            .count()
    }

    /// 把超过可见上限的公平等待项按 FIFO 补进可见段；预取仍排在所有可见项之后。
    pub(super) fn promote_visible_backlog(&mut self) {
        while self.visible_queue_len() < QUIET_THUMB_VISIBLE_CAP {
            let Some((source, px, ix)) = self.visible_backlog.pop_front() else {
                break;
            };
            let key = (source.clone(), px);
            if self.pending.contains(&key)
                || self.entries.contains_key(&key)
                || self.failed.contains(&key)
                || self.cloud.contains(&key)
                || self.canceled.contains(&key)
                || self.retryable_failed.contains_key(&key)
                || self
                    .queue
                    .iter()
                    .any(|(s, p, _)| s == &source && *p == px)
            {
                continue;
            }
            let vis_len = self.visible_queue_len();
            self.queue.insert(vis_len, (source, px, ix));
            self.visible_queued.insert(key);
        }
    }

    pub(crate) fn backlog_len(&self) -> usize {
        self.visible_backlog.len()
    }

    pub(crate) fn backlog_flat_ixs(&self) -> Vec<usize> {
        self.visible_backlog.iter().map(|(_, _, ix)| *ix).collect()
    }

    pub(crate) fn timeline_dir(&self) -> i8 {
        self.timeline_dir
    }

    /// 请求缩略图：当前可见按请求顺序排在预取之前（FIFO），有空闲后台槽位就立即派发。
    pub(crate) fn request(
        &mut self,
        key: &(PathBuf, u32),
        flat_ix: usize,
        bg: &crate::bg::Bg,
        priority: QuietThumbPriority,
    ) {
        // cloud 与 entries/failed/pending 同等去重：已标云端占位的键绝不重复入队/重发，
        // 直到用户显式刷新/重试（切库或 invalidate 会清理该状态）。
        if self.entries.contains_key(key)
            || self.failed.contains(key)
            || self.pending.contains(key)
            || self.cloud.contains(key)
            || self.canceled.contains(key)
            || self.retryable_failed.contains_key(key)
        {
            return;
        }
        self.prune_visible_queued();
        if let Some(slot) = self
            .queue
            .iter()
            .position(|(k, px, _)| k == &key.0 && *px == key.1)
        {
            // 后台派生预填任务固定不受换窗取消；普通排队项仍随可见位置更新。
            if self.queue[slot].2 != QUIET_THUMB_PINNED {
                self.queue[slot].2 = flat_ix;
            }
            if priority == QuietThumbPriority::Visible && !self.visible_queued.contains(key) {
                // 已在队内的预取项被可见渲染命中：移到可见段末尾，保留可见顺序而不倒序插队首。
                let entry = self.queue.remove(slot).expect(crate::i18n::t("刚定位到的排队项"));
                let vis_len = self.visible_queue_len();
                self.queue.insert(vis_len, entry);
                self.visible_queued.insert(key.clone());
            }
            return;
        }
        if let Some(slot) = self
            .visible_backlog
            .iter()
            .position(|(k, px, _)| k == &key.0 && *px == key.1)
        {
            if priority == QuietThumbPriority::Visible && self.visible_backlog[slot].2 != flat_ix {
                self.visible_backlog[slot].2 = flat_ix;
            }
            if priority == QuietThumbPriority::Visible {
                self.promote_visible_backlog();
                self.pump(bg);
            }
            return;
        }
        let vis_len = self.visible_queue_len();
        if priority == QuietThumbPriority::Visible {
            let pinned = flat_ix == QUIET_THUMB_PINNED;
            if pinned {
                // 手动预览/重试固定请求永远排到队首优先派发，不受上限/等待队列阻塞。
                self.visible_queued.insert(key.clone());
                self.queue.insert(0, (key.0.clone(), key.1, flat_ix));
            } else if vis_len >= QUIET_THUMB_VISIBLE_CAP || !self.visible_backlog.is_empty() {
                if self.visible_backlog.len() < QUIET_THUMB_VISIBLE_BACKLOG_CAP {
                    self.visible_backlog.push_back((key.0.clone(), key.1, flat_ix));
                }
                self.pump(bg);
                return;
            } else {
                self.visible_queued.insert(key.clone());
                self.queue.insert(vis_len, (key.0.clone(), key.1, flat_ix));
            }
        } else {
            if self.queue.len() >= QUIET_THUMB_QUEUE_CAP {
                return;
            }
            self.queue.push_back((key.0.clone(), key.1, flat_ix));
        }
        self.pump(bg);
    }

    /// 把排队请求填满空闲后台槽位；每批结果回来（`apply_quiet_thumb`）后再泵下一批。
    pub(crate) fn pump(&mut self, bg: &crate::bg::Bg) {
        while self.pending.len() < QUIET_THUMB_INFLIGHT {
            self.promote_visible_backlog();
            let Some((source, px, _)) = self.queue.pop_front() else {
                break;
            };
            let key = (source, px);
            self.visible_queued.remove(&key);
            if self.pending.contains(&key)
                || self.entries.contains_key(&key)
                || self.failed.contains(&key)
                || self.cloud.contains(&key)
                || self.canceled.contains(&key)
                || self.retryable_failed.contains_key(&key)
            {
                continue;
            }
            let generation = self.generation;
            let cancel = Arc::new(AtomicBool::new(false));
            self.pending.insert(key.clone());
            self.in_flight.insert(key.clone(), (generation, cancel.clone()));
            bg.send(crate::bg::Job::QuietThumb {
                source: key.0,
                px: key.1,
                cache_root: self.cache_root.clone(),
                generation,
                cancel,
            });
        }
        // 即使后台槽位本轮已满，也把空出的可见段位置从公平后备队列补齐。
        self.promote_visible_backlog();
    }


    /// 同一资产在本地已缓存的任意尺寸缩略图（云端占位只作低透明度底图，不联网不请求）。
    pub(crate) fn cached_thumb_for_source(&self, source: &std::path::Path) -> Option<PathBuf> {
        let mut best: Option<(u32, &PathBuf)> = None;
        for ((path, px), file) in &self.entries {
            if path.as_path() == source && best.is_none_or(|(seen, _)| *px < seen) {
                best = Some((*px, file));
            }
        }
        best.map(|(_, file)| file.clone())
    }

    /// iCloud 时间线滚动方向：按像素位置判断（停住/微小抖动沿用上次方向）。
    pub(crate) fn observe_timeline_scroll(&mut self, scroll_top: f32) -> i8 {
        let probe = if scroll_top.is_finite() {
            scroll_top.max(0.0)
        } else {
            0.0
        };
        match self.timeline_last_scroll {
            Some(prev) if probe > prev + 0.5 => self.timeline_dir = 1,
            Some(prev) if probe + 0.5 < prev => self.timeline_dir = -1,
            _ => {}
        }
        self.timeline_last_scroll = Some(probe);
        self.timeline_dir
    }

    #[cfg(test)]
    pub(crate) fn queued_flat_ixs(&self) -> Vec<usize> {
        self.queue.iter().map(|(_, _, ix)| *ix).collect()
    }
}
