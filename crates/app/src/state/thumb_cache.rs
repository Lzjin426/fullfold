//! 图库缩略图内存缓存与单帧加载闸门：按条目 / 尺寸保存派生缩略图路径，
//! 清缓存与换库推进代际以丢弃迟到后台回包。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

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
    /// 缩略图代际：换库后递增，迟到旧请求回包据此丢弃，避免写回旧路径。
    generation: u64,
}

/// 512 缩略图路径表上限：大库滚动后切空间回来不能把可见卡片路径挤出内存表。
/// 路径字符串很小（约 100 字节），20k 条仅占数 MB，远低于解码位图预算红线。
const THUMB_CAP_512: usize = 20_000;
const THUMB_CAP_1024: usize = 48;

/// 缩略图路径索引目录（位于 `cache/thumbs/` 下）：由后台在生成成功后写入
/// `<item_id>-<px>.path`（内容为最终 jpg 文件名），让列表缩略图在内存表被清空或
/// 跨会话后仍能直接拼出缓存路径并经 `is_file` 命中，不必再等后台回包。
pub(crate) const THUMB_HINT_DIR: &str = ".by-item";

/// 资料库缩略图缓存目录：`<meta>/cache/thumbs`。
pub(crate) fn thumbs_cache_dir(root: &Path) -> PathBuf {
    fullfold_core::meta_dir(root).join("cache").join("thumbs")
}

fn safe_hint_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn thumb_hint_path(thumbs_dir: &Path, id: &str, px: u32) -> Option<PathBuf> {
    safe_hint_id(id).then(|| {
        thumbs_dir
            .join(THUMB_HINT_DIR)
            .join(format!("{id}-{px}.path"))
    })
}

/// 后台生成/取回缩略图后登记最终 jpg 文件名；内容未变时不重复写盘。
pub(crate) fn write_thumb_hint(final_path: &Path, id: &str, px: u32) {
    let Some(file_name) = final_path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    if file_name.is_empty()
        || !file_name.ends_with(".jpg")
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.contains(':')
    {
        return;
    }
    let Some(thumbs_dir) = final_path.parent() else {
        return;
    };
    let Some(hint) = thumb_hint_path(thumbs_dir, id, px) else {
        return;
    };
    if std::fs::read_to_string(&hint).ok().is_some_and(|text| text.trim() == file_name) {
        return;
    }
    if let Some(parent) = hint.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(hint, file_name);
}

/// 直接解析已登记的缩略图缓存路径并校验文件仍在盘；命中即零后台往返直出。
pub(crate) fn resolve_thumb_hint(thumbs_dir: &Path, id: &str, px: u32) -> Option<PathBuf> {
    let hint = thumb_hint_path(thumbs_dir, id, px)?;
    let raw = std::fs::read_to_string(hint).ok()?;
    let name = raw.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || !name.ends_with(".jpg")
    {
        return None;
    }
    let path = thumbs_dir.join(name);
    path.is_file().then_some(path)
}

/// 条目封面刷新/驱逐时清掉旧路径索引，避免继续指向已失效的旧尺寸文件。
pub(crate) fn remove_thumb_hints(thumbs_dir: &Path, id: &str, sizes: &[u32]) {
    for px in sizes {
        if let Some(hint) = thumb_hint_path(thumbs_dir, id, *px) {
            let _ = std::fs::remove_file(hint);
        }
    }
}

/// 该路径是否是 Gallery 网格共用规格（512）的缩略图缓存文件。
pub(crate) fn is_gallery_grid_thumb_path(path: &Path, thumbs_dir: &Path) -> bool {
    path.parent() == Some(thumbs_dir)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains("-512"))
}

/// 释放队列过滤：与 Gallery 网格共享/正在保留区里的路径一律跳过，交给 LRU 自然回收。
pub(crate) fn filter_gallery_shared_release_paths(
    paths: Vec<PathBuf>,
    protected: &std::collections::VecDeque<PathBuf>,
    thumbs_dir: Option<&Path>,
) -> Vec<PathBuf> {
    paths
        .into_iter()
        .filter(|path| {
            !protected.iter().any(|item| item == path)
                && !thumbs_dir.is_some_and(|dir| is_gallery_grid_thumb_path(path, dir))
        })
        .collect()
}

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

    /// 接收后台缩略图结果前校验代际与在途登记：换库后的迟到旧回包直接丢弃。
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
        // 同一 (id, px) 重复写入时先去重，避免顺序表残留重复项导致误淘汰。
        if let Some(pos) = q.iter().position(|entry| entry == &id) {
            q.remove(pos);
        }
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

#[cfg(test)]
#[path = "../../tests/unit/thumb_hint_tests.rs"]
mod thumb_hint_tests;
