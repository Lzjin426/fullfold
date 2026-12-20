//! 只读磁盘占用统计（设置 → 存储与数据）：按真实文件大小区分图片 / 剪藏 / 缓存 / 其余。
//!
//! 只做有界本地遍历：不跟随符号链接、不写库、超上限即停止；缓存字节只取现有
//! `CacheUsage`（可删可重建），绝不计入原数据。

use std::path::Path;

use crate::api::CacheUsage;

/// 单次统计最多访问的条目数（防止超大目录长时间扫描）。
pub const STORAGE_USAGE_MAX_ENTRIES: usize = 250_000;

/// 设置页「磁盘空间」四段真实占用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageUsage {
    /// 图库目录内图片原文件字节数。
    pub images_bytes: u64,
    /// 文章 / 视频 / 附件等非图片剪藏文件字节数。
    pub clips_bytes: u64,
    /// 可删重建的缩略图缓存与 SQLite 索引（来自 `CacheUsage`）。
    pub cache_bytes: u64,
    /// 其余元数据（`item.json` 等非缓存文件）。
    pub other_bytes: u64,
}

impl StorageUsage {
    /// 全部占用合计。
    pub fn total_bytes(&self) -> u64 {
        self.images_bytes
            .saturating_add(self.clips_bytes)
            .saturating_add(self.cache_bytes)
            .saturating_add(self.other_bytes)
    }
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "heic", "heif", "avif", "svg",
    "ico",
];

fn is_image_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.as_str()))
}

struct WalkBudget {
    remaining: usize,
}

impl WalkBudget {
    fn take(&mut self) -> bool {
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

/// 统计一个图库目录的真实占用：图片 / 剪藏按扩展名归类，缓存取 `cache`（不重复计 `cache/`
/// 与 `index.db`），元数据目录其余文件归「其余」。任何读取错误都跳过，绝不 panic。
pub fn scan_library(root: &Path, cache: &CacheUsage) -> StorageUsage {
    let mut usage = StorageUsage {
        cache_bytes: cache.total_bytes(),
        ..StorageUsage::default()
    };
    let meta = crate::meta_dir(root);
    let mut budget = WalkBudget {
        remaining: STORAGE_USAGE_MAX_ENTRIES,
    };
    let mut content = ContentTotals::default();
    walk_content(root, &meta, 0, &mut budget, &mut content);
    let mut meta_other = 0u64;
    walk_meta(&meta, 0, &mut budget, &mut content, &mut meta_other);
    usage.images_bytes = content.images;
    usage.clips_bytes = content.clips;
    usage.other_bytes = content.other + meta_other;
    usage
}

#[derive(Default)]
struct ContentTotals {
    images: u64,
    clips: u64,
    other: u64,
}

impl ContentTotals {
    fn add(&mut self, path: &Path, bytes: u64) {
        if path.file_name().is_some_and(|name| name == "item.json") {
            self.other = self.other.saturating_add(bytes);
        } else if is_image_file(path) {
            self.images = self.images.saturating_add(bytes);
        } else {
            self.clips = self.clips.saturating_add(bytes);
        }
    }
}

const MAX_DEPTH: usize = 8;

fn walk_content(
    dir: &Path,
    meta: &Path,
    depth: usize,
    budget: &mut WalkBudget,
    totals: &mut ContentTotals,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !budget.take() {
            return;
        }
        let path = entry.path();
        if path == meta {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk_content(&path, meta, depth + 1, budget, totals);
        } else if file_type.is_file() {
            let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            totals.add(&path, bytes);
        }
    }
}

fn walk_meta(
    dir: &Path,
    depth: usize,
    budget: &mut WalkBudget,
    totals: &mut ContentTotals,
    other: &mut u64,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !budget.take() {
            return;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let name = entry.file_name();
            // 缓存目录由 `CacheUsage` 统计；回收站里仍是用户原文件，按内容归类。
            if depth == 0 && name == "cache" {
                continue;
            }
            if depth == 0 && name == "trash" {
                let mut trash = ContentTotals::default();
                walk_content(&path, Path::new(""), 0, budget, &mut trash);
                totals.images = totals.images.saturating_add(trash.images);
                totals.clips = totals.clips.saturating_add(trash.clips);
                totals.other = totals.other.saturating_add(trash.other);
                continue;
            }
            walk_meta(&path, depth + 1, budget, totals, other);
        } else if file_type.is_file() {
            if depth == 0 && path.file_name().is_some_and(|n| n == "index.db") {
                continue;
            }
            let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            *other = other.saturating_add(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_classifies_real_files_and_keeps_cache_separate() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let meta = crate::meta_dir(root);
        std::fs::create_dir_all(meta.join("cache/thumbs")).unwrap();
        std::fs::create_dir_all(root.join("2026/2026-12/item-1")).unwrap();
        std::fs::create_dir_all(meta.join("trash/item-2")).unwrap();
        std::fs::create_dir_all(root.join("inbox")).unwrap();
        std::fs::write(root.join("inbox/photo.JPG"), vec![0u8; 1000]).unwrap();
        std::fs::write(root.join("inbox/article.md"), vec![0u8; 300]).unwrap();
        std::fs::write(meta.join("cache/thumbs/t.jpg"), vec![0u8; 700]).unwrap();
        std::fs::write(meta.join("index.db"), vec![0u8; 50]).unwrap();
        // 真实布局：item.json 位于 <根>/YYYY/YYYY-MM/<id>/ 内容目录与回收站条目目录内。
        std::fs::write(root.join("2026/2026-12/item-1/item.json"), vec![0u8; 40]).unwrap();
        std::fs::write(meta.join("trash/item-2/item.json"), vec![0u8; 30]).unwrap();
        std::fs::write(meta.join("trash/item-2/photo.png"), vec![0u8; 200]).unwrap();
        std::fs::write(meta.join("library.json"), vec![0u8; 25]).unwrap();

        let cache = CacheUsage {
            thumbs_bytes: 700,
            index_bytes: 50,
        };
        let usage = scan_library(root, &cache);
        assert_eq!(usage.images_bytes, 1000 + 200);
        assert_eq!(usage.clips_bytes, 300, "item.json 不应计入剪藏内容");
        assert_eq!(usage.cache_bytes, 750);
        assert_eq!(usage.other_bytes, 40 + 30 + 25);
        assert_eq!(
            usage.total_bytes(),
            1000 + 200 + 300 + 750 + 40 + 30 + 25
        );
    }

    #[test]
    fn missing_root_returns_only_cache_without_panicking() {
        let cache = CacheUsage {
            thumbs_bytes: 12,
            index_bytes: 3,
        };
        let usage = scan_library(Path::new("/definitely/not/here/fullfold-test"), &cache);
        assert_eq!(usage.cache_bytes, 15);
        assert_eq!(usage.images_bytes + usage.clips_bytes + usage.other_bytes, 0);
    }
}
