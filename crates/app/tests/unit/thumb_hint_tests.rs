//! 缩略图路径索引直出、512 路径表容量与切空间共享纹理保护回归。

use std::collections::VecDeque;
use std::path::PathBuf;

use super::{
    THUMB_HINT_DIR, ThumbCache, filter_gallery_shared_release_paths, is_gallery_grid_thumb_path,
    remove_thumb_hints, resolve_thumb_hint, write_thumb_hint,
};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "fullfold_thumb_hint_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn thumb_hint_resolves_existing_file_and_rejects_missing_or_unsafe_names() {
    let dir = temp_dir("resolve");
    let thumbs = dir.join("cache/thumbs");
    std::fs::create_dir_all(&thumbs).unwrap();
    let jpg = thumbs.join("abc-123-512.jpg");
    std::fs::write(&jpg, b"jpg").unwrap();
    write_thumb_hint(&jpg, "cap_1", 512);
    assert!(thumbs.join(THUMB_HINT_DIR).join("cap_1-512.path").is_file());

    // 命中：零后台往返直接返回已存在路径。
    assert_eq!(resolve_thumb_hint(&thumbs, "cap_1", 512), Some(jpg.clone()));
    // 尺寸不同无登记 → 未命中，继续走后台请求。
    assert_eq!(resolve_thumb_hint(&thumbs, "cap_1", 1024), None);
    // 非法 id（可能路径穿越）不得生成索引。
    write_thumb_hint(&jpg, "../evil", 512);
    assert_eq!(resolve_thumb_hint(&thumbs, "../evil", 512), None);

    // 目标文件被删除后，索引即使残留也不得返回不存在的路径。
    std::fs::remove_file(&jpg).unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, "cap_1", 512), None);

    // 写入恶意内容（分隔符/越界）也不能逃出 thumbs 目录。
    std::fs::create_dir_all(thumbs.join(THUMB_HINT_DIR)).unwrap();
    std::fs::write(thumbs.join(THUMB_HINT_DIR).join("cap_2-512.path"), "../outside.jpg").unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, "cap_2", 512), None);

    // 封面刷新驱逐时清掉旧索引。
    let jpg2 = thumbs.join("def-456-512.jpg");
    std::fs::write(&jpg2, b"jpg").unwrap();
    write_thumb_hint(&jpg2, "cap_3", 512);
    assert!(resolve_thumb_hint(&thumbs, "cap_3", 512).is_some());
    remove_thumb_hints(&thumbs, "cap_3", &[512]);
    assert_eq!(resolve_thumb_hint(&thumbs, "cap_3", 512), None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn thumb_cache_512_paths_survive_large_gallery_and_1024_churn() {
    let mut cache = ThumbCache::default();
    for i in 0..1500 {
        cache.insert(format!("cap_{i}"), 512, PathBuf::from(format!("/tmp/{i}-512.jpg")));
    }
    // 旧上限 1000 会把最早的 500 条挤出；现在 512 路径表必须保留整库路径。
    assert!(cache.peek("cap_0", 512).is_some(), "大库旧 512 路径不得被 LRU 挤掉");
    assert!(cache.peek("cap_1499", 512).is_some());

    for i in 0..64 {
        cache.insert(format!("large_{i}"), 1024, PathBuf::from(format!("/tmp/l{i}-1024.jpg")));
    }
    assert!(cache.peek("cap_0", 512).is_some(), "1024 预览路径淘汰不得影响 512 网格路径");

    // 重复写入同一 (id, px) 不应在顺序表留重复项。
    cache.insert("cap_0".to_string(), 512, PathBuf::from("/tmp/new-0-512.jpg"));
    assert_eq!(
        cache.peek("cap_0", 512),
        Some(PathBuf::from("/tmp/new-0-512.jpg"))
    );
    let duplicates = cache
        .order
        .get(&512)
        .map(|order| order.iter().filter(|id| *id == "cap_0").count())
        .unwrap_or(0);
    assert_eq!(duplicates, 1);
}

#[test]
fn space_switch_release_skips_gallery_shared_and_protected_paths() {
    let dir = temp_dir("release");
    let thumbs = dir.join("cache/thumbs");
    std::fs::create_dir_all(&thumbs).unwrap();
    let clip_inline = dir.join("2026/cap_clip/files/inline/a.png");
    let grid_512 = thumbs.join("abc-123-512.jpg");
    let grid_card = thumbs.join("abc-123-512-card512.jpg");
    let preview_1024 = thumbs.join("abc-123-1024.jpg");
    let protected_orig = dir.join("2026/cap_img/files/original.jpg");

    assert!(is_gallery_grid_thumb_path(&grid_512, &thumbs));
    assert!(is_gallery_grid_thumb_path(&grid_card, &thumbs));
    assert!(!is_gallery_grid_thumb_path(&preview_1024, &thumbs));
    assert!(!is_gallery_grid_thumb_path(&clip_inline, &thumbs));

    let protected = VecDeque::from(vec![protected_orig.clone()]);
    let kept = filter_gallery_shared_release_paths(
        vec![
            grid_512,
            grid_card,
            preview_1024.clone(),
            protected_orig,
            clip_inline.clone(),
        ],
        &protected,
        Some(&thumbs),
    );
    assert_eq!(kept, vec![preview_1024, clip_inline]);
    let _ = std::fs::remove_dir_all(&dir);
}
