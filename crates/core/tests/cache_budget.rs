//! 派生缓存上界与存储页统计/清理的集成回归：Apple/视频缓存也必须被统计、裁剪、清空。

use std::fs::FileTimes;
use std::path::Path;
use std::time::{Duration, SystemTime};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

use fullfold_core::cache::{
    remove_legacy_apple_live_cache, trim_after_cache_write, trim_cache_root,
    PREVIEW_CACHE_MAX_BYTES, THUMB_CACHE_MAX_BYTES,
};
use fullfold_core::{Backend, Filter, Fullfold, ImportSource, Sort};

fn write_bytes(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn sparse(path: &Path, len: u64, age_secs: u64) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let file = std::fs::File::create(path).unwrap();
    file.set_len(len).unwrap();
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 - age_secs);
    file.set_times(FileTimes::new().set_modified(time)).unwrap();
}

fn dir_total(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                dir_total(&path)
            } else {
                entry.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

#[test]
fn cache_usage_and_clear_cover_apple_and_video_subdirectories() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let backend = Fullfold::open(&root).unwrap();
    let cache = fullfold_core::meta_dir(&root).join("cache");
    let expected = 100u64 + 200 + 300 + 400 + 500;
    write_bytes(&cache.join("thumbs/core.jpg"), &vec![1u8; 100]);
    write_bytes(&cache.join("apple-photos/thumbs/a.jpg"), &vec![2u8; 200]);
    write_bytes(&cache.join("apple-photos/previews/p.jpg"), &vec![3u8; 300]);
    write_bytes(&cache.join("apple-photos/videos/v.mov"), &vec![4u8; 400]);
    write_bytes(&cache.join("video-thumbs/v.jpg"), &vec![5u8; 500]);

    let usage = backend.cache_usage().unwrap();
    assert!(
        usage.thumbs_bytes >= expected,
        "Apple 缩略图/预览/视频与视频封面缓存必须计入 cache_usage：{} < {expected}",
        usage.thumbs_bytes
    );
    let freed = backend.clear_cache().unwrap();
    assert!(freed >= expected, "clear_cache 必须释放全部派生缓存：{freed}");
    assert_eq!(backend.cache_usage().unwrap().thumbs_bytes, 0, "清理后归零");
    assert!(!cache.join("apple-photos").exists());
    assert!(!cache.join("video-thumbs").exists());
}

#[test]
fn legacy_apple_live_cache_is_removed_but_other_caches_are_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let legacy = cache.join("apple-photos/live");
    write_bytes(&legacy.join("old.mov"), b"legacy-live");
    let keep = cache.join("apple-photos/previews/keep.jpg");
    write_bytes(&keep, b"keep");

    assert!(remove_legacy_apple_live_cache(&cache));
    assert!(!legacy.exists(), "旧版实况伴生视频缓存目录必须被清理");
    assert!(keep.is_file(), "其它预览缓存不得受影响");
    assert!(
        !remove_legacy_apple_live_cache(&cache),
        "目录不存在时幂等返回 false"
    );
}

#[test]
fn trim_cache_root_enforces_thumb_and_preview_budgets() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let thumbs = cache.join("apple-photos/thumbs");
    let old_thumb = thumbs.join("old.jpg");
    let mid_thumb = thumbs.join("mid.jpg");
    let new_thumb = thumbs.join("new.jpg");
    let chunk = 40 * 1024 * 1024; // 三份 120 MB + 视频封面 10 MB = 130 MB > 128 MB
    sparse(&old_thumb, chunk, 300);
    sparse(&mid_thumb, chunk, 200);
    sparse(&new_thumb, chunk, 100);
    sparse(&cache.join("video-thumbs/v.jpg"), 10 * 1024 * 1024, 50);

    trim_cache_root(&cache, None);
    assert!(!old_thumb.exists(), "超限时必须按 mtime 淘汰最旧缩略图");
    assert!(mid_thumb.exists() && new_thumb.exists());
    let thumb_total = dir_total(&thumbs) + dir_total(&cache.join("video-thumbs"));
    assert!(
        thumb_total <= THUMB_CACHE_MAX_BYTES,
        "缩略图缓存合计必须 ≤ 128 MB：{thumb_total}"
    );

    let old_preview = cache.join("apple-photos/previews/old.jpg");
    let old_video = cache.join("apple-photos/videos/old.mov");
    let new_video = cache.join("apple-photos/videos/new.mov");
    // 三份各 200 MB 共 600 MB > 512 MB：淘汰最旧一份后剩 400 MB。
    let preview_chunk = 200 * 1024 * 1024;
    sparse(&old_preview, preview_chunk, 300);
    sparse(&old_video, preview_chunk, 200);
    sparse(&new_video, preview_chunk, 100);
    trim_cache_root(&cache, None);
    assert!(!old_preview.exists(), "预览/视频临时缓存超限必须淘汰最旧文件");
    assert!(old_video.exists() && new_video.exists());
    let preview_total = dir_total(&cache.join("apple-photos/previews"))
        + dir_total(&cache.join("apple-photos/videos"));
    assert!(
        preview_total <= PREVIEW_CACHE_MAX_BYTES,
        "预览/视频缓存合计必须 ≤ 512 MB：{preview_total}"
    );
}

#[test]
fn trim_after_cache_write_trims_only_apple_and_video_trees() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let thumbs = cache.join("apple-photos/thumbs");
    let old = thumbs.join("old.jpg");
    sparse(&old, THUMB_CACHE_MAX_BYTES / 2, 300);
    let mid = thumbs.join("mid.jpg");
    sparse(&mid, THUMB_CACHE_MAX_BYTES / 2, 200);
    let fresh = thumbs.join("fresh.jpg");
    sparse(&fresh, THUMB_CACHE_MAX_BYTES / 2, 0);
    // 写入新缓存后触发裁剪：新写入的文件保留，最旧文件被淘汰。
    trim_after_cache_write(&fresh, Some(&fresh));
    assert!(fresh.exists());
    assert!(!old.exists());
    assert!(dir_total(&thumbs) <= THUMB_CACHE_MAX_BYTES);
    // 非目标缓存目录（核心 thumbs）不受影响。
    let core_thumb = cache.join("thumbs/core.jpg");
    write_bytes(&core_thumb, b"keep");
    trim_after_cache_write(&core_thumb, None);
    assert!(core_thumb.exists());
}

#[test]
fn protected_oversized_file_survives_trim_and_tmp_files_are_not_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let videos = cache.join("apple-photos/videos");
    let old_a = videos.join("old-a.mov");
    let old_b = videos.join("old-b.mov");
    let dest = videos.join("just-downloaded.mov");
    let tmp_write = videos.join("just-downloaded.mov.7.tmp");
    sparse(&old_a, 100 * 1024 * 1024, 300);
    sparse(&old_b, 100 * 1024 * 1024, 200);
    // 单个受保护的新文件本身就超过 512 MB 预算，也不能被自己触发的裁剪删掉。
    sparse(&dest, PREVIEW_CACHE_MAX_BYTES + 1, 0);
    // 正在写盘的 .tmp 临时文件既不参与统计，也不允许被裁剪删除。
    sparse(&tmp_write, PREVIEW_CACHE_MAX_BYTES + 10 * 1024 * 1024, 0);

    trim_after_cache_write(&dest, Some(&dest));

    assert!(dest.is_file(), "受保护的刚下载视频即使单文件超限也必须保留");
    assert!(!old_a.exists() && !old_b.exists(), "其它旧缓存文件必须全部淘汰");
    assert!(tmp_write.is_file(), ".tmp 临时写入文件绝不能被裁剪删除");
}

fn png_bytes(rgb: [u8; 3]) -> Vec<u8> {
    let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(96, 72, Rgba([rgb[0], rgb[1], rgb[2], 255])));
    let mut out = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
        .expect("encode png");
    out
}

fn import_png(backend: &Fullfold, name: &str, bytes: Vec<u8>) -> fullfold_core::ItemId {
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: name.to_string(),
            }],
            &mut |_| {},
        )
        .expect("import");
    assert_eq!(report.imported, 1);
    report.imported_ids[0].clone()
}

#[test]
fn clear_cache_removes_derived_thumbs_keeps_originals_and_rebuilds_on_demand() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let backend = Fullfold::open(&root).unwrap();
    let id = import_png(&backend, "keep.png", png_bytes([220, 40, 80]));
    let original = backend.original_path(&id).unwrap();
    let original_bytes = std::fs::read(&original).unwrap();
    let item_json_path = original
        .parent()
        .and_then(|files| files.parent())
        .expect("item dir")
        .join("item.json");
    let item_json_bytes = std::fs::read(&item_json_path).unwrap();

    let thumb = backend.thumbnail(&id, 512).unwrap();
    assert!(thumb.is_file(), "缩略图应先落在派生缓存中");
    assert!(
        thumb.starts_with(fullfold_core::meta_dir(&root).join("cache/thumbs")),
        "缩略图必须位于可重建派生目录：{}",
        thumb.display()
    );
    assert!(backend.cache_usage().unwrap().thumbs_bytes > 0);

    let freed = backend.clear_cache().unwrap();
    assert!(freed > 0, "清理应释放派生缩略图字节");
    assert!(!thumb.exists(), "派生缩略图必须被删除");
    assert_eq!(backend.cache_usage().unwrap().thumbs_bytes, 0);
    assert!(original.is_file(), "原图绝不能被清理缓存删除");
    assert_eq!(std::fs::read(&original).unwrap(), original_bytes, "原图内容不得改变");
    assert!(item_json_path.is_file(), "item.json 不得被删除");
    assert_eq!(
        std::fs::read(&item_json_path).unwrap(),
        item_json_bytes,
        "item.json 不得被改写"
    );
    assert!(
        fullfold_core::meta_dir(&root).join("index.db").is_file(),
        "派生索引不属于缓存清理目标"
    );

    // 无需重启：同一库实例下按需重建缩略图，结果可读且回到派生目录。
    let rebuilt = backend.thumbnail(&id, 512).unwrap();
    assert!(rebuilt.is_file(), "清理后应能按需重建缩略图");
    assert!(backend.cache_usage().unwrap().thumbs_bytes > 0);
    assert!(backend.query(&Filter::default(), Sort::AddedDesc, 0, 20).unwrap().total >= 1);
}

#[test]
fn clear_cache_failure_returns_error_and_preserves_originals() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let backend = Fullfold::open(&root).unwrap();
    let id = import_png(&backend, "safe.png", png_bytes([30, 140, 220]));
    let original = backend.original_path(&id).unwrap();
    let item_json = original
        .parent()
        .and_then(|files| files.parent())
        .expect("item dir")
        .join("item.json");
    let cache = fullfold_core::meta_dir(&root).join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    // 用普通文件占住派生缓存目录路径，模拟无法删除的缓存目标。
    let blocker = cache.join("thumbs");
    if blocker.is_dir() {
        std::fs::remove_dir_all(&blocker).unwrap();
    }
    write_bytes(&blocker, b"not-a-directory");

    let result = backend.clear_cache();
    assert!(result.is_err(), "无法删除派生缓存时必须返回错误而不是静默成功");
    assert!(original.is_file(), "清理失败也不得触碰原图");
    assert!(item_json.is_file(), "清理失败也不得触碰 item.json");
}
