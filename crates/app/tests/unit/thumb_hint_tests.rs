//! 缩略图路径索引直出、校验失效、512 路径表容量与切空间共享纹理保护回归。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use super::{
    THUMB_HINT_DIR, ThumbCache, clear_thumb_hints, filter_gallery_shared_release_paths,
    is_gallery_grid_thumb_path, prune_thumb_hints, remove_thumb_hints, resolve_thumb_hint,
    write_thumb_hint,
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

fn thumbs_of(root: &Path) -> PathBuf {
    root.join(".fullfold/cache/thumbs")
}

fn make_source(root: &Path, id: &str, bytes: &[u8]) -> PathBuf {
    let source = root
        .join("2026/2026-12")
        .join(id)
        .join("files/original.jpg");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, bytes).unwrap();
    source
}

fn source_mtime_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn make_target_ext(
    thumbs: &Path,
    id: &str,
    px: u32,
    source: &Path,
    card_crop: bool,
    ext: &str,
) -> PathBuf {
    let mtime = source_mtime_ms(source);
    let norm = if px >= 1024 {
        1024
    } else if px >= 384 {
        512
    } else {
        256
    };
    let name = if card_crop {
        format!("v2-vid-{id}-{mtime}-card2-1024.{ext}")
    } else {
        format!("v2-vid-{id}-{mtime}-{norm}.{ext}")
    };
    let path = thumbs.join(name);
    std::fs::write(&path, b"thumb").unwrap();
    path
}

fn make_target(thumbs: &Path, id: &str, px: u32, source: &Path, card_crop: bool) -> PathBuf {
    make_target_ext(thumbs, id, px, source, card_crop, "jpg")
}

#[test]
fn thumb_hint_resolves_existing_file_and_reloads_across_restart() {
    let root = temp_dir("resolve");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let source = make_source(&root, "cap_1", b"source-v1");
    let jpg = make_target(&thumbs, "cap_1", 512, &source, false);
    write_thumb_hint(&jpg, &root, "lib_a", "cap_1", 512, &source);
    let hint = thumbs.join(THUMB_HINT_DIR).join("cap_1-512.path");
    assert!(hint.is_file());
    let raw = std::fs::read_to_string(&hint).unwrap();
    assert!(raw.starts_with("ff-thumb-hint-v4\n"));
    assert!(raw.contains(&format!("lib=lib_a\nitem=cap_1\npx=512\nfile={}", jpg.file_name().unwrap().to_str().unwrap())));

    // 重启模拟：内存 ThumbCache 全新（空表），仍可直接解析持久化索引并 is_file 命中。
    let _fresh_memory = ThumbCache::default();
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_1", 512),
        Some(jpg.clone())
    );
    // 不同尺寸无对应登记 → 未命中，回退正常缩略图请求。
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_1", 1024), None);

    // 索引可删重建：删掉 .by-item 后未命中；后台成功重新写入后恢复直出。
    clear_thumb_hints(&thumbs);
    assert!(!hint.exists());
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_1", 512), None);
    write_thumb_hint(&jpg, &root, "lib_a", "cap_1", 512, &source);
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_1", 512), Some(jpg));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn source_mtime_only_change_rejects_hint_even_with_same_length() {
    let root = temp_dir("mtime");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let source = make_source(&root, "cap_m", b"same-length");
    let jpg = make_target(&thumbs, "cap_m", 512, &source, false);
    write_thumb_hint(&jpg, &root, "lib_a", "cap_m", 512, &source);
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_m", 512),
        Some(jpg)
    );

    // 只把源文件 mtime 改掉（长度不变）：源身份已变，旧 hint 必须拒绝并清理。
    let file = std::fs::File::options().write(true).open(&source).unwrap();
    let new_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    file.set_times(std::fs::FileTimes::new().set_modified(new_time)).unwrap();
    drop(file);
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_m", 512), None);
    assert!(!thumbs.join(THUMB_HINT_DIR).join("cap_m-512.path").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn article_recapture_overwriting_cover_invalidates_old_hint_even_if_old_jpg_remains() {
    let root = temp_dir("recapture");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let source = make_source(&root, "cap_article", b"old-cover-bytes");
    let old_jpg = make_target(&thumbs, "cap_article", 512, &source, true);
    write_thumb_hint(&old_jpg, &root, "lib_a", "cap_article", 512, &source);
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_article", 512),
        Some(old_jpg.clone())
    );

    // 重抓覆盖同路径封面（内容长度/修改时间变化），旧 jpg 仍留在磁盘上：
    // 旧 hint 必须校验失败并被清理，不能跨会话继续命中旧封面。
    std::fs::write(&source, b"new-cover-bytes-much-longer").unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_article", 512), None);
    assert!(!thumbs.join(THUMB_HINT_DIR).join("cap_article-512.path").exists());
    assert!(old_jpg.is_file(), "旧缓存 jpg 文件本身可能尚未被清理");

    // 重新生成的新封面缩略图登记后可正常命中。
    let new_jpg = make_target(&thumbs, "cap_article", 512, &source, true);
    write_thumb_hint(&new_jpg, &root, "lib_a", "cap_article", 512, &source);
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_article", 512),
        Some(new_jpg)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn video_download_invalidates_hints_for_all_sizes_including_128px() {
    let root = temp_dir("video_sizes");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let source = make_source(&root, "cap_v", b"poster-v1");
    let jpg_128 = make_target(&thumbs, "cap_v", 128, &source, false);
    let jpg_512 = make_target(&thumbs, "cap_v", 512, &source, false);
    let jpg_1024 = make_target(&thumbs, "cap_v", 1024, &source, false);
    write_thumb_hint(&jpg_128, &root, "lib_a", "cap_v", 128, &source);
    write_thumb_hint(&jpg_512, &root, "lib_a", "cap_v", 512, &source);
    write_thumb_hint(&jpg_1024, &root, "lib_a", "cap_v", 1024, &source);
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_v", 128), Some(jpg_128));
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_v", 512), Some(jpg_512));
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_v", 1024), Some(jpg_1024));
    // 额外未知尺寸 key 也应在清理时被前缀扫描删除。
    let extra = thumbs.join(THUMB_HINT_DIR).join("cap_v-384.path");
    std::fs::write(&extra, b"stale").unwrap();

    // 前缀相近的其他条目（cap_v-extra）不得被误删。
    let other_src = make_source(&root, "cap_v-extra", b"other");
    let other = make_target(&thumbs, "cap_v-extra", 512, &other_src, false);
    write_thumb_hint(&other, &root, "lib_a", "cap_v-extra", 512, &other_src);

    remove_thumb_hints(&thumbs, "cap_v");

    let hint_dir = thumbs.join(THUMB_HINT_DIR);
    for name in ["cap_v-128.path", "cap_v-512.path", "cap_v-1024.path", "cap_v-384.path"] {
        assert!(!hint_dir.join(name).exists(), "{name} 必须被失效清理");
    }
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_v", 512), None);
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_v-extra", 512),
        Some(other),
        "前缀相近的其他条目不得被清理"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn corrupt_old_cross_library_and_traversal_hints_are_rejected_and_removed() {
    let root = temp_dir("reject");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let hint_dir = thumbs.join(THUMB_HINT_DIR);
    std::fs::create_dir_all(&hint_dir).unwrap();
    let source = make_source(&root, "cap_x", b"source");
    let jpg = make_target(&thumbs, "cap_x", 512, &source, false);
    write_thumb_hint(&jpg, &root, "lib_a", "cap_x", 512, &source);
    let hint = hint_dir.join("cap_x-512.path");
    let valid = std::fs::read_to_string(&hint).unwrap();

    // 跨库：即使 hint 文件被带进当前库缓存目录也必须拒绝。
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_b", "cap_x", 512), None);
    assert!(!hint.exists(), "跨库 hint 必须清理");

    // 旧版 v1 hint（仅文件名）必须拒绝。
    std::fs::write(&hint, jpg.file_name().unwrap().to_str().unwrap()).unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_x", 512), None);
    assert!(!hint.exists());

    // 目录穿越（src/file 指向库外或带 ..）必须拒绝。
    for bad in [
        valid.replace("src=2026/2026-12/cap_x/files/original.jpg", "src=../outside.jpg"),
        valid.replace(&format!("file={}", jpg.file_name().unwrap().to_str().unwrap()), "file=../evil.jpg"),
        valid.replace("item=cap_x", "item=cap_y"),
        valid.replace("px=512", "px=1024"),
    ] {
        assert_ne!(bad, valid);
        std::fs::write(&hint, bad).unwrap();
        assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_x", 512), None);
        assert!(!hint.exists());
    }

    // 损坏内容 / 缺字段 / 文件名不符合 core cache_path 结构必须拒绝。
    for bad in [
        "garbage".to_string(),
        valid.replace("\nlen=6", "\nlen=abc"),
        valid.replace(&format!("file={}", jpg.file_name().unwrap().to_str().unwrap()), "file=random.jpg"),
    ] {
        std::fs::write(&hint, bad).unwrap();
        assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_x", 512), None);
        assert!(!hint.exists());
    }

    // 目标 jpg 不存在时拒绝并清理。
    write_thumb_hint(&jpg, &root, "lib_a", "cap_x", 512, &source);
    std::fs::remove_file(&jpg).unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_x", 512), None);
    assert!(!hint.exists());

    // 非法 id（可能路径穿越）不得生成索引。
    let jpg_evil = thumbs.join("vid-evil-1-512.jpg");
    std::fs::write(&jpg_evil, b"jpg").unwrap();
    write_thumb_hint(&jpg_evil, &root, "lib_a", "../evil", 512, &source);
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "../evil", 512), None);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn thumb_hint_prune_is_bounded_and_keeps_newest_entries() {
    let root = temp_dir("prune");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let source = make_source(&root, "cap_p", b"src");
    let mut targets = Vec::new();
    for i in 0..5 {
        let id = format!("cap_p{i}");
        let jpg = make_target(&thumbs, &id, 512, &source, false);
        write_thumb_hint(&jpg, &root, "lib_a", &id, 512, &source);
        targets.push((id, jpg));
    }
    prune_thumb_hints(&thumbs, 3);
    let remaining = std::fs::read_dir(thumbs.join(THUMB_HINT_DIR))
        .unwrap()
        .flatten()
        .count();
    assert_eq!(remaining, 3, "有界清理必须把索引条数压回上限");
    let _ = std::fs::remove_dir_all(&root);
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
    let grid_512 = thumbs.join("v2-abc-123-512.jpg");
    let grid_png = thumbs.join("v2-def-456-512.png");
    let grid_card = thumbs.join("v2-abc-123-card2-1024.png");
    let legacy_card = thumbs.join("v2-abc-123-512-card512.png");
    let preview_1024 = thumbs.join("v2-abc-123-1024.jpg");
    let legacy_512 = thumbs.join("abc-123-512.jpg");
    let protected_orig = dir.join("2026/cap_img/files/original.jpg");

    assert!(is_gallery_grid_thumb_path(&grid_512, &thumbs));
    assert!(is_gallery_grid_thumb_path(&grid_png, &thumbs));
    assert!(is_gallery_grid_thumb_path(&grid_card, &thumbs));
    assert!(
        !is_gallery_grid_thumb_path(&legacy_card, &thumbs),
        "旧 -card512 缓存不再属于有效网格缩略图"
    );
    assert!(!is_gallery_grid_thumb_path(&preview_1024, &thumbs));
    assert!(!is_gallery_grid_thumb_path(&legacy_512, &thumbs));
    assert!(!is_gallery_grid_thumb_path(&clip_inline, &thumbs));

    let protected = VecDeque::from(vec![protected_orig.clone()]);
    let kept = filter_gallery_shared_release_paths(
        vec![
            grid_512,
            grid_png,
            grid_card,
            preview_1024.clone(),
            legacy_512.clone(),
            protected_orig,
            clip_inline.clone(),
        ],
        &protected,
        Some(&thumbs),
    );
    assert_eq!(kept, vec![preview_1024, legacy_512, clip_inline]);
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn transparent_png_hint_resolves_and_legacy_jpg_targets_are_rejected() {
    let root = temp_dir("png");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let source = make_source(&root, "cap_png", b"transparent-source");
    let png = make_target_ext(&thumbs, "cap_png", 512, &source, false, "png");
    write_thumb_hint(&png, &root, "lib_a", "cap_png", 512, &source);
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_png", 512),
        Some(png.clone())
    );

    // 旧命名（无 v2 版本段）即使写成新 hint 头也必须拒绝并清理，避免继续命中黑底旧 JPEG。
    let legacy = thumbs.join(format!(
        "vid-cap_png-{}-512.jpg",
        source_mtime_ms(&source)
    ));
    std::fs::write(&legacy, b"old-black-jpg").unwrap();
    let hint = thumbs.join(THUMB_HINT_DIR).join("cap_png-512.path");
    let valid = std::fs::read_to_string(&hint).unwrap();
    write_thumb_hint(&legacy, &root, "lib_a", "cap_png", 512, &source);
    assert_eq!(
        std::fs::read_to_string(&hint).unwrap(),
        valid,
        "旧版文件名不得被登记覆盖现有合法索引"
    );
    let legacy_hint = valid.replace(
        png.file_name().unwrap().to_str().unwrap(),
        legacy.file_name().unwrap().to_str().unwrap(),
    );
    std::fs::write(&hint, legacy_hint).unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_png", 512), None);
    assert!(!hint.exists());
    let _ = std::fs::remove_dir_all(&root);
}


#[test]
fn legacy_card512_cache_is_not_hit_and_new_card_cover_hint_is_registered() {
    let root = temp_dir("card_legacy");
    let thumbs = thumbs_of(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    let source = make_source(&root, "cap_card", b"cover-source");
    let mtime = source_mtime_ms(&source);
    let old = thumbs.join(format!("v2-vid-cap_card-{mtime}-512-card512.jpg"));
    std::fs::write(&old, b"old-blurry-card").unwrap();
    // 旧文件名既不能写进新 hint，也不能被解析命中。
    write_thumb_hint(&old, &root, "lib_a", "cap_card", 512, &source);
    let hint = thumbs.join(THUMB_HINT_DIR).join("cap_card-512.path");
    assert!(!hint.exists(), "旧 -card512 缓存不得登记为新版索引");
    let valid = format!(
        "ff-thumb-hint-v4\nlib=lib_a\nitem=cap_card\npx=512\nfile={}\nsrc=2026/2026-12/cap_card/files/original.jpg\nmtime={mtime}\nlen=12\n",
        old.file_name().unwrap().to_str().unwrap()
    );
    std::fs::create_dir_all(hint.parent().unwrap()).unwrap();
    std::fs::write(&hint, valid).unwrap();
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_card", 512),
        None,
        "旧 -card512 文件即使有 hint 也必须拒绝"
    );
    assert!(!hint.exists(), "失效旧 hint 必须清理");

    // 新的 card2-1024 封面可登记并直出。
    let new_card = make_target(&thumbs, "cap_card", 512, &source, true);
    write_thumb_hint(&new_card, &root, "lib_a", "cap_card", 512, &source);
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_card", 512),
        Some(new_card.clone())
    );
    // 卡片封面只允许登记在 512 槽位。
    write_thumb_hint(&new_card, &root, "lib_a", "cap_card", 1024, &source);
    assert!(!thumbs.join(THUMB_HINT_DIR).join("cap_card-1024.path").exists());
    // 普通 512 缩略图不受影响。
    let normal = make_target(&thumbs, "cap_card_n", 512, &source, false);
    write_thumb_hint(&normal, &root, "lib_a", "cap_card_n", 512, &source);
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, "lib_a", "cap_card_n", 512),
        Some(normal)
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map(|b| u32::from(*b)).unwrap_or(0);
        let b2 = chunk.get(2).map(|b| u32::from(*b)).unwrap_or(0);
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn horizontal_png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 120, 255])
    });
    let mut bytes = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut bytes),
        img.as_raw(),
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )
    .expect("编码 PNG");
    bytes
}

/// B1 回归：旧版库宽横图文章封面在 `.by-item/<id>-512.path` 登记了普通
/// `v2-...-512.jpg`（旧 `ff-thumb-hint-v3`），新版本不得直出旧 512；旧头与新头
/// 的普通 512 hint 对文章封面都应拒绝并按需重建 `card2-1024`（1920×700 → 1024×373）。
#[test]
fn v019_wide_article_normal_512_hint_rebuilds_card2_cover() {
    use fullfold_core::{
        Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    };
    use fullfold_core::thumb_names::{self, CacheFormat};

    let dir = temp_dir("v019_article");
    let root = dir.join("library");
    let backend = Fullfold::open(&root).expect("打开测试库");
    let url = "https://example.com/wide/cover.png".to_string();
    let data = format!("data:image/png;base64,{}", b64(&horizontal_png(1920, 700)));
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/wide".to_string(),
            title: "宽横图文章".to_string(),
            site: "example.com".to_string(),
            author: None,
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: vec![CaptureImage {
            url: url.clone(),
            alt: "封面".to_string(),
            caption: String::new(),
            width: 0,
            height: 0,
            role: "cover".to_string(),
            data_base64: Some(data),
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: format!("# 测试\n\n![封面]({url})\n"),
            html: format!("<html><body><h1>测试</h1><img src=\"{url}\"></body></html>"),
            text: "测试".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("保存文章");
    let id = report.items[0].clone();
    let info = backend.info();
    let thumbs = thumbs_of(&root);

    // 模拟旧版生成的普通 512 缩略图（宽横图会走回退路径）。
    let old_thumb = backend.thumbnail(&id, 512).expect("旧普通 512 缩略图");
    let old_name = old_thumb.file_name().unwrap().to_str().unwrap().to_string();
    let parsed = thumb_names::decode(&old_name).expect("解析普通 512 名");
    assert!(!parsed.card_crop && parsed.px == 512);
    let source = backend.preview_path(&id).expect("封面源");
    let meta = std::fs::metadata(&source).unwrap();
    let mtime = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let src_rel = source
        .strip_prefix(&root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let hint = thumbs.join(THUMB_HINT_DIR).join(format!("{id}-512.path"));
    std::fs::create_dir_all(hint.parent().unwrap()).unwrap();

    // 旧头 v3：升级到 v4 后一律拒绝并清理索引，用户普通缩略图文件本身保留。
    let old_hint = format!(
        "ff-thumb-hint-v3\nlib={}\nitem={id}\npx=512\nfile={old_name}\nsrc={src_rel}\nmtime={mtime}\nlen={}\n",
        info.id,
        meta.len()
    );
    std::fs::write(&hint, &old_hint).unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, &root, &info.id, &id, 512), None);
    assert!(!hint.exists(), "旧 v3 普通 512 索引必须被拒绝清理");
    assert!(old_thumb.is_file(), "旧普通 512 缩略图文件不得被删除");

    // 当前头 v4 指向普通 512 也不行：文章封面 512 槽位不接受普通缩略图直出。
    std::fs::write(&hint, old_hint.replace("ff-thumb-hint-v3", "ff-thumb-hint-v4")).unwrap();
    assert_eq!(resolve_thumb_hint(&thumbs, &root, &info.id, &id, 512), None);
    assert!(!hint.exists(), "文章封面的普通 512 索引必须拒绝清理");

    // 写入侧同样拒绝为文章封面登记普通 512 缩略图。
    write_thumb_hint(&old_thumb, &root, &info.id, &id, 512, &source);
    assert!(!hint.exists(), "不得为文章封面登记普通 512 索引");

    // 首次显示触发 card_cover 重建独立 card2-1024（1920×700 横图不裁，缩到 1024×373）。
    let cover = backend.card_cover(&id, 512).expect("重建文章封面");
    let cover_name = cover.file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(
        cover_name,
        thumb_names::encode_card_cover(
            &parsed.key,
            parsed.mtime,
            thumb_names::CARD_COVER_WIDTH,
            CacheFormat::Jpeg,
        ),
        "应产出 card2-1024 缓存键"
    );
    let decoded = image::load_from_memory(&std::fs::read(&cover).unwrap()).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (1024, 373));
    assert!(old_thumb.is_file(), "生成新封面不得删旧缩略图");

    // 成功后登记 v4 索引，后续可直出新 card2 封面。
    write_thumb_hint(&cover, &root, &info.id, &id, 512, &source);
    assert!(hint.is_file());
    assert_eq!(
        resolve_thumb_hint(&thumbs, &root, &info.id, &id, 512),
        Some(cover.clone())
    );
    let raw = std::fs::read_to_string(&hint).unwrap();
    assert!(raw.starts_with("ff-thumb-hint-v4\n"));
    assert!(raw.contains(&format!("file={cover_name}")));
    assert!(raw.contains("card2-1024"));
    let _ = std::fs::remove_dir_all(&dir);
}
