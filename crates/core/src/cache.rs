//! 可删重建缓存目录的容量上限与确定性裁剪（缩略图 / Apple 预览与视频临时缓存）。
//!
//! 真相源始终是 `item.json` 与原始文件；这里只处理 `.fullfold/cache/` 下的派生文件。

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Apple / 视频缩略图缓存（`apple-photos/thumbs` 与 `video-thumbs`）合计上限：128 MB。
pub const THUMB_CACHE_MAX_BYTES: u64 = 128 * 1024 * 1024;
/// Apple 高清预览、按需视频临时缓存（`apple-photos/previews` 与 `videos`）合计上限：512 MB。
pub const PREVIEW_CACHE_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// 清理旧版预览实况导出的伴生视频缓存目录（`apple-photos/live`）。
///
/// 旧链路已移除；只删除库缓存目录内的这一子目录（拒绝符号链接），不触碰图库原始文件。
/// 返回是否确实删除了该目录。
pub fn remove_legacy_apple_live_cache(cache_root: &Path) -> bool {
    let dir = cache_root.join("apple-photos").join("live");
    let Ok(meta) = std::fs::symlink_metadata(&dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    std::fs::remove_dir_all(&dir).is_ok()
}

/// 被纳入统计 / 清理的缓存子目录（相对 lib 的 `.fullfold/cache`）。
pub fn tracked_cache_subdirs(cache_root: &Path) -> [PathBuf; 3] {
    [
        cache_root.join("thumbs"),
        cache_root.join("apple-photos"),
        cache_root.join("video-thumbs"),
    ]
}

#[derive(Clone)]
struct CacheFile {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

fn collect_files(dir: &Path, out: &mut Vec<CacheFile>) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            total = total.saturating_add(collect_files(&path, out));
        } else if file_type.is_file() {
            // 临时写入文件（`<dest>.<seq>.tmp`）仍在写盘，既不参与预算统计也不允许被裁剪。
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
            {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let len = meta.len();
            total = total.saturating_add(len);
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            out.push(CacheFile {
                path,
                len,
                modified,
            });
        }
    }
    total
}

/// 按 mtime（旧的优先）+ 路径字典序确定性淘汰，直到所有目录合计不超过 `max_bytes`。
///
/// `protected` 指向刚写入/刚下载的文件：即使该单文件本身已超过预算也绝不删除它，
/// 只删光其它旧文件后返回（下一轮继续保留当前刚写入结果）。
/// 返回实际释放的字节数。目录不存在或未超限时不做任何删除。
pub fn trim_dirs_to_budget(dirs: &[PathBuf], max_bytes: u64, protected: Option<&Path>) -> u64 {
    let mut files = Vec::new();
    let mut total = 0u64;
    for dir in dirs {
        total = total.saturating_add(collect_files(dir, &mut files));
    }
    if total <= max_bytes {
        return 0;
    }
    files.sort_by(|a, b| {
        a.modified
            .cmp(&b.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    let protected_canon = protected.and_then(|path| path.canonicalize().ok());
    let mut removed = 0u64;
    for file in files {
        if total <= max_bytes {
            break;
        }
        if protected.is_some_and(|path| {
            file.path == path
                || protected_canon.as_deref().is_some_and(|canon| {
                    file.path.canonicalize().ok().as_deref() == Some(canon)
                })
        }) {
            continue;
        }
        if std::fs::remove_file(&file.path).is_ok() {
            total = total.saturating_sub(file.len);
            removed = removed.saturating_add(file.len);
        }
    }
    removed
}

/// 按两组预算裁剪整个库缓存：缩略图 ≤128 MB，预览/视频临时拉取 ≤512 MB。
pub fn trim_cache_root(cache_root: &Path, protected: Option<&Path>) {
    let apple = cache_root.join("apple-photos");
    trim_dirs_to_budget(
        &[apple.join("thumbs"), cache_root.join("video-thumbs")],
        THUMB_CACHE_MAX_BYTES,
        protected,
    );
    trim_dirs_to_budget(
        &[apple.join("previews"), apple.join("videos")],
        PREVIEW_CACHE_MAX_BYTES,
        protected,
    );
}

/// 写入新缓存文件后调用：只对 Apple / 视频缓存目录按需触发轻量裁剪。
pub fn trim_after_cache_write(dest: &Path, protected: Option<&Path>) {
    let mut cache_root = None;
    for ancestor in dest.ancestors() {
        let Some(name) = ancestor.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name == "apple-photos" || name == "video-thumbs" {
            cache_root = ancestor.parent().map(Path::to_path_buf);
            break;
        }
    }
    if let Some(root) = cache_root {
        trim_cache_root(&root, protected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::FileTimes;
    use std::time::Duration;

    fn touch(path: &Path, len: u64, age_secs: u64) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let file = std::fs::File::create(path).unwrap();
        file.set_len(len).unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 - age_secs);
        file.set_times(FileTimes::new().set_modified(time)).unwrap();
    }

    #[test]
    fn trim_is_deterministic_and_evicts_oldest_first() {
        let dir = std::env::temp_dir().join(format!(
            "fullfold_cache_trim_unit_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let a = dir.join("a.jpg");
        let b = dir.join("b.jpg");
        let c = dir.join("c.jpg");
        touch(&a, 60, 300);
        touch(&b, 60, 200);
        touch(&c, 60, 100);
        let removed = trim_dirs_to_budget(&[dir.clone()], 130, None);
        assert_eq!(removed, 60);
        assert!(!a.exists(), "最旧的 a 必须被淘汰");
        assert!(b.exists() && c.exists());
        // 再裁剪到 60：只剩最新的 c。
        let removed2 = trim_dirs_to_budget(&[dir.clone()], 60, None);
        assert_eq!(removed2, 60);
        assert!(!b.exists() && c.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
