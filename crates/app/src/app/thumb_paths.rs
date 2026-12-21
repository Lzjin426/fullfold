//! 缩略图路径直出与切空间纹理保护。

use crate::*;

/// 给可见 Gallery 512 缩略图保留的纹理条目上限（约 64 张 512 RGBA ≈ 64 MB 封顶，
/// 其余条目仍严格受主预算约束；切到剪藏浏览时不被 Clips 解码挤出缓存）。
const GALLERY_PROTECTED_MAX: usize = 64;
/// 布局未就绪哨兵（与 set_space / Query 写入的初始签名一致）。
const LAYOUT_UNSET: (u8, usize, usize, u32, bool) = (255, 0, 0, 0, false);

impl AppView {
    pub fn thumb_for(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        // 官网 iframe 已滚出视口：离屏休眠期间不再发起新解码，回屏后按可见卡片补载。
        #[cfg(target_family = "wasm")]
        if !self.web_demo_visible {
            return None;
        }
        let cached = self.library.thumbs.get(id, px);
        if cached.is_some() {
            return cached;
        }
        // 已有落在盘上的缩略图索引：直接拼出缓存路径并 is_file 命中，不等后台回包。
        if let Some(path) = self.resolve_hint_thumb(id, px) {
            return Some(path);
        }
        let key = (id.to_string(), px);
        if self.library.thumbs.pending.contains(&key)
            || self.library.thumbs.failed.contains(&key)
        {
            return None;
        }
        // 网页版每帧最多发起 3 张新缩略图（360px）：快滚跨过几十张时，其余卡片
        // 本帧保留骨架，渲染结束处会再要一帧继续按可见顺序加载；命中缓存零延迟。
        // 桌面端配额为 usize::MAX，行为与旧版完全一致。
        if !self.library.thumbs.gate.admit(false, THUMB_LOADS_PER_FRAME) {
            return None;
        }
        self.library.thumbs.pending.insert(key);
        self.bg.send(Job::Thumb {
            id: id.to_string(),
            px,
            generation: self.library.thumbs.generation(),
        });
        None
    }

    fn resolve_hint_thumb(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        #[cfg(target_family = "wasm")]
        {
            let _ = (id, px);
            None
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let lib = self.lib.as_ref()?;
            let root = lib.root.clone();
            let library_id = lib.id.clone();
            let thumbs_dir = crate::state::thumb_cache::thumbs_cache_dir(&root);
            let path = crate::state::thumb_cache::resolve_thumb_hint(
                &thumbs_dir,
                &root,
                &library_id,
                id,
                px,
            )?;
            self.library.thumbs.insert(id.to_string(), px, path.clone());
            Some(path)
        }
    }

    /// 记住本帧真正渲染过的 Gallery 缩略图路径（帧首汇总去重为有界保留区）。
    pub(crate) fn note_gallery_thumb_path(&mut self, path: &std::path::Path) {
        if self.space != AppSpace::Gallery {
            return;
        }
        self.library.gallery_frame_paths.push(path.to_path_buf());
    }

    /// 把上一帧渲染过的 Gallery 缩略图登记为图片缓存的保留区（不被 Clips 淘汰挤出）。
    /// 保留区只在可见集合真正变化时更新，稳定帧不会每帧重写缓存。
    pub(crate) fn sync_gallery_protected_images(&mut self, cx: &mut Context<Self>) {
        let frame_paths = std::mem::take(&mut self.library.gallery_frame_paths);
        if !frame_paths.is_empty() {
            let mut next = std::collections::VecDeque::new();
            for path in frame_paths {
                if let Some(pos) = next.iter().position(|item| item == &path) {
                    next.remove(pos);
                }
                next.push_back(path);
            }
            while next.len() > GALLERY_PROTECTED_MAX {
                next.pop_front();
            }
            if next != self.library.gallery_protected_paths {
                self.library.gallery_protected_paths = next;
                self.library.gallery_protection_dirty = true;
            }
        }
        if !self.library.gallery_protection_dirty {
            return;
        }
        self.library.gallery_protection_dirty = false;
        let paths: Vec<PathBuf> = self.library.gallery_protected_paths.iter().cloned().collect();
        let cache = self.library.image_cache.clone();
        cache.update(cx, |cache, _| cache.set_protected_paths(paths));
    }

    /// 条目失效（重抓/换封面/视频下载/删除）：同时清内存路径与磁盘上全部尺寸（含 128px）索引。
    pub(crate) fn evict_item_thumbnails(&mut self, id: &str) {
        self.library.thumbs.evict_item(id);
        #[cfg(not(target_family = "wasm"))]
        if let Some(lib) = &self.lib {
            let thumbs_dir = crate::state::thumb_cache::thumbs_cache_dir(&lib.root);
            crate::state::thumb_cache::remove_thumb_hints(&thumbs_dir, id);
        }
    }

    fn gallery_thumbs_dir(&self) -> Option<PathBuf> {
        self.lib
            .as_ref()
            .map(|lib| crate::state::thumb_cache::thumbs_cache_dir(&lib.root))
    }

    /// 该路径是否可能被 Gallery 网格共享（当前受保护路径，或缓存里的 512 网格缩略图）。
    pub(crate) fn is_gallery_shared_thumb_path(&self, path: &std::path::Path) -> bool {
        if self
            .library
            .gallery_protected_paths
            .iter()
            .any(|item| item == path)
        {
            return true;
        }
        let Some(thumbs_dir) = self.gallery_thumbs_dir() else {
            return false;
        };
        crate::state::thumb_cache::is_gallery_grid_thumb_path(path, &thumbs_dir)
    }

    /// 新空间首帧 rows 重建完成后，把延迟的旧空间图片释放真正入队；
    /// 仍被 Gallery 网格共享/保护的路径永不强制释放，交给缓存 LRU 自然回收。
    pub(crate) fn flush_deferred_image_releases(&mut self) {
        if self.library.deferred_image_releases.is_empty()
            || self.collection.layout_sig == LAYOUT_UNSET
        {
            return;
        }
        let paths = std::mem::take(&mut self.library.deferred_image_releases);
        let thumbs_dir = self.gallery_thumbs_dir();
        let kept = crate::state::thumb_cache::filter_gallery_shared_release_paths(
            paths,
            &self.library.gallery_protected_paths,
            thumbs_dir.as_deref(),
        );
        self.library.pending_image_releases.extend(kept);
    }
}
