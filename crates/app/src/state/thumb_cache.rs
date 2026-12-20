//! 图库缩略图内存缓存与单帧加载闸门：按条目 / 尺寸保存派生缩略图路径，
//! 清缓存与换库推进代际以丢弃迟到后台回包。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use fullfold_core::ItemId;

/// 缩略图单帧加载闸门（纯逻辑，便于单测）：
/// 命中缓存永远放行且不占配额；未命中时每帧最多 `quota` 个，超出的记 `deferred`，
/// 由渲染结束处再要一帧，下一帧继续按可见卡片加载。
#[derive(Default)]
pub(crate) struct ThumbFrameGate {
    started: usize,
    pub(crate) deferred: bool,
}

impl ThumbFrameGate {
    pub(crate) fn reset(&mut self) {
        self.started = 0;
        self.deferred = false;
    }

    /// 返回本帧是否允许发起这次加载。`cache_hit` 直接放行且不计配额。
    pub(crate) fn admit(&mut self, cache_hit: bool, quota: usize) -> bool {
        if cache_hit {
            return true;
        }
        if self.started < quota {
            self.started += 1;
            return true;
        }
        self.deferred = true;
        false
    }
}

#[derive(Default)]
pub(crate) struct ThumbCache {
    entries: HashMap<(ItemId, u32), PathBuf>,
    order: HashMap<u32, VecDeque<ItemId>>,
    pub(crate) pending: HashSet<(ItemId, u32)>,
    pub(crate) failed: HashSet<(ItemId, u32)>,
    /// 单帧新缩略图配额；桌面端配额为 `usize::MAX`，行为与旧版完全一致。
    pub(crate) gate: ThumbFrameGate,
    /// 缩略图代际：清理缓存 / 换库后递增，迟到旧请求回包据此丢弃，避免写回已删路径。
    generation: u64,
}

const THUMB_CAP_512: usize = 1000;
const THUMB_CAP_1024: usize = 48;

/// 保守的「可能为动图」扩展名路由提示；真实动静以 `media_sniff` 嗅探为准，禁止据此直连原件。
pub(crate) fn is_animated_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "gif" | "webp" | "apng" | "avif"
    )
}

/// Quiet 静态预览是否需要后台转成静态 JPEG：动图与 GPUI 不一定能直接解码的格式都走缩略图。
pub(crate) fn quiet_needs_static_thumb(ext: &str) -> bool {
    let ext = ext.to_ascii_lowercase();
    is_animated_ext(&ext) || !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "svg" | "bmp")
}

impl ThumbCache {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.pending.clear();
        self.failed.clear();
        self.gate.reset();
        self.generation = self.generation.wrapping_add(1);
    }

    /// 当前缩略图代际：随后台请求发出，回包时校验。
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// 接收后台缩略图结果前校验代际与在途登记：清理缓存后的迟到旧回包直接丢弃。
    pub(crate) fn accept_result(&mut self, id: &str, px: u32, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.pending.contains(&(id.to_string(), px))
    }

    pub(crate) fn get(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        let key = (id.to_string(), px);
        let path = self.entries.get(&key).cloned()?;
        if let Some(q) = self.order.get_mut(&px) {
            if let Some(pos) = q.iter().position(|x| x == id) {
                q.remove(pos);
            }
            q.push_back(id.to_string());
        }
        Some(path)
    }

    /// 只读查询、不刷新 LRU 顺序：供「能否释放」判定使用，避免副作用把条目触热。
    pub(crate) fn peek(&self, id: &str, px: u32) -> Option<PathBuf> {
        self.entries.get(&(id.to_string(), px)).cloned()
    }

    pub(crate) fn insert(&mut self, id: String, px: u32, path: PathBuf) {
        let key = (id.clone(), px);
        self.entries.insert(key, path);
        self.pending.remove(&(id.clone(), px));
        let q = self.order.entry(px).or_default();
        q.push_back(id.clone());
        let cap = if px >= 1024 {
            THUMB_CAP_1024
        } else {
            THUMB_CAP_512
        };
        while q.len() > cap {
            if let Some(old) = q.pop_front() {
                self.entries.remove(&(old, px));
            }
        }
    }

    pub(crate) fn mark_failed(&mut self, id: &str, px: u32) {
        self.pending.remove(&(id.to_string(), px));
        self.failed.insert((id.to_string(), px));
    }

    pub(crate) fn failed(&self, id: &str, px: u32) -> bool {
        self.failed.contains(&(id.to_string(), px))
    }

    /// 条目封面变了（如视频下载后补抽首帧）：清掉该条目所有尺寸的缓存与负缓存，
    /// 下一帧按新封面重新取缩略图。
    pub(crate) fn evict_item(&mut self, id: &str) {
        self.entries.retain(|(entry_id, _), _| entry_id != id);
        for order in self.order.values_mut() {
            while let Some(pos) = order.iter().position(|entry_id| entry_id == id) {
                order.remove(pos);
            }
        }
        self.pending.retain(|(entry_id, _)| entry_id != id);
        self.failed.retain(|(entry_id, _)| entry_id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::ThumbCache;
    use std::path::PathBuf;

    #[test]
    fn evict_item_clears_all_sizes_entries_failed_and_pending() {
        let mut cache = ThumbCache::default();
        cache.insert("cap_a".to_string(), 256, PathBuf::from("/tmp/a256.jpg"));
        cache.insert("cap_a".to_string(), 512, PathBuf::from("/tmp/a512.jpg"));
        cache.mark_failed("cap_a", 1024);
        cache.pending.insert(("cap_a".to_string(), 128));
        cache.insert("cap_b".to_string(), 512, PathBuf::from("/tmp/b512.jpg"));
        cache.mark_failed("cap_b", 256);

        // 下载补出首帧封面后：动态改写的条目缓存必须整体驱逐。
        cache.evict_item("cap_a");

        assert!(cache.peek("cap_a", 256).is_none(), "旧缩略图必须清掉");
        assert!(cache.peek("cap_a", 512).is_none());
        assert!(!cache.failed("cap_a", 1024), "负缓存必须驱逐");
        assert!(!cache.failed("cap_a", 256));
        assert!(!cache.pending.contains(&("cap_a".to_string(), 128)));
        assert!(
            cache.order.values().all(|order| !order.contains(&"cap_a".to_string())),
            "LRU 顺序表不得残留被驱逐条目"
        );

        // 其它条目不受影响。
        assert_eq!(cache.peek("cap_b", 512), Some(PathBuf::from("/tmp/b512.jpg")));
        assert!(cache.failed("cap_b", 256));
    }

    #[test]
    fn clear_discards_paths_failures_pending_and_rejects_old_generation() {
        let mut cache = ThumbCache::default();
        cache.insert("cap_a".to_string(), 512, PathBuf::from("/tmp/old-a.jpg"));
        cache.mark_failed("cap_b", 256);
        cache.pending.insert(("cap_c".to_string(), 512));
        let before = cache.generation();

        cache.clear();

        assert!(cache.peek("cap_a", 512).is_none(), "旧缩略图路径必须清空");
        assert!(!cache.failed("cap_b", 256), "旧失败状态必须清空");
        assert!(!cache.pending.contains(&("cap_c".to_string(), 512)));
        assert_eq!(cache.generation(), before.wrapping_add(1), "清理必须推进代际");
        assert!(
            !cache.accept_result("cap_c", 512, before),
            "清理前发出的迟到回包必须按旧代际丢弃"
        );
        assert!(
            !cache.accept_result("cap_c", 512, cache.generation()),
            "清理后不在途的条目也不得接收结果"
        );

        // 清理后重新发起的请求可正常接收并写入新路径。
        cache.pending.insert(("cap_d".to_string(), 512));
        let current_gen = cache.generation();
        assert!(cache.accept_result("cap_d", 512, current_gen));
        cache.insert("cap_d".to_string(), 512, PathBuf::from("/tmp/new-d.jpg"));
        assert_eq!(cache.peek("cap_d", 512), Some(PathBuf::from("/tmp/new-d.jpg")));
    }
}

#[cfg(test)]
#[path = "../../tests/unit/thumb_frame_gate_tests.rs"]
mod thumb_frame_gate_tests;
