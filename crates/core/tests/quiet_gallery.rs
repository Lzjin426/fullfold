//! Quiet 图库扫描的集成测试：真实临时库文件，覆盖引用提取、多文档共用、
//! 未归类兜底、截断与 mtime 增量缓存。

use std::path::{Path, PathBuf};

use fullfold_core::quiet_gallery::scan;
use fullfold_core::quiet_image_size::image_size;

fn temp_base(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "fullfold_qgallery_it_{}_{}",
        tag,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn groups_shared_refs_and_uncategorized_from_real_files() {
    let base = temp_base("groups");
    let root = base.join("quiet-lib");
    let cache = base.join("cache/quiet-gallery.json");
    // 资产：两张共享图 + 一张未引用图 + 一个非图片文件 + .quiet 内部对象。
    write(&root.join(".assets/shared.png"), b"png");
    write(&root.join(".assets/sub/deep.jpg"), b"jpg");
    write(&root.join(".assets/unused.webp"), b"webp");
    write(&root.join(".assets/notes.md"), b"# not image");
    write(&root.join(".quiet/objects/aa/bb.png"), b"ignored");
    // 根文档（xml）引用共享图与子目录图；子文件夹 md 文档引用共享图（相对 ..）。
    write(
        &root.join("灵感.xml"),
        br#"<doc><p>t</p><img src=".assets/shared.png"/><img src=".assets/sub/deep.jpg"/></doc>"#,
    );
    write(
        &root.join("项目/周记.md"),
        b"# \xe5\x91\xa8\xe8\xae\xb0\n\n![s](../.assets/shared.png)\n\n```md\n![skip](.assets/shared.png)\n```\n",
    );

    let result = scan(&root, Some(&cache)).unwrap();
    let gallery = result.gallery;
    assert_eq!(gallery.total_images, 3);
    assert_eq!(gallery.docs_total, 2);
    assert_eq!(gallery.groups.len(), 2, "两篇文档都有引用");
    let root_doc = gallery
        .groups
        .iter()
        .find(|g| g.title == "灵感")
        .expect("根文档分组");
    assert_eq!(root_doc.folder, "");
    assert_eq!(root_doc.images.len(), 2);
    let sub_doc = gallery
        .groups
        .iter()
        .find(|g| g.title == "周记")
        .expect("子文件夹文档分组");
    assert_eq!(sub_doc.folder, "项目");
    assert_eq!(sub_doc.images.len(), 1, "围栏代码块里的图片不算引用");
    assert_eq!(sub_doc.images[0].rel, ".assets/shared.png");
    // 同一张图可被多篇文档共用，但未归类只收真正没人引用的。
    assert_eq!(gallery.uncategorized.len(), 1);
    assert_eq!(gallery.uncategorized[0].rel, ".assets/unused.webp");

    // 缓存文件真实落盘，且第二次扫描零解析（mtime+大小未变）。
    assert!(cache.is_file(), "索引缓存应写入调用方给出的路径");
    let again = scan(&root, Some(&cache)).unwrap();
    assert!(again.stats.cache_loaded);
    assert_eq!(again.stats.docs_parsed, 0);
    assert_eq!(again.gallery.groups, gallery.groups);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn no_image_limit_truncation() {
    // 旧实现超过 5000 张会截断；现在扫描结果必须全量收录。
    let base = temp_base("nolimit");
    let root = base.join("quiet-lib");
    for i in 0..7 {
        write(&root.join(format!(".assets/p{i}.png")), b"x");
    }
    let result = scan(&root, None).unwrap();
    assert_eq!(result.gallery.total_images, 7);
    assert_eq!(result.gallery.uncategorized.len(), 7);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn changed_doc_reparses_only_itself() {
    let base = temp_base("reparse");
    let root = base.join("quiet-lib");
    let cache = base.join("cache.json");
    write(&root.join(".assets/a.png"), b"a");
    write(&root.join(".assets/b.png"), b"b");
    write(&root.join("one.xml"), br#"<img src=".assets/a.png"/>"#.as_ref());
    write(&root.join("two.xml"), br#"<img src=".assets/b.png"/>"#.as_ref());
    let first = scan(&root, Some(&cache)).unwrap();
    assert_eq!(first.stats.docs_parsed, 2);
    // 等一毫秒确保 mtime 变化可被观察到。
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&root.join("two.xml"), br#"<img src=".assets/a.png"/>"#.as_ref());
    let second = scan(&root, Some(&cache)).unwrap();
    assert_eq!(second.stats.docs_parsed, 1, "只重新解析改动过的文档");
    let two = second
        .gallery
        .groups
        .iter()
        .find(|g| g.title == "two")
        .unwrap();
    assert_eq!(two.images[0].rel, ".assets/a.png");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn missing_quiet_root_reports_not_found() {
    let base = temp_base("missing");
    let err = scan(&base.join("no-such-lib"), None).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("不可用") || text.contains("不存在"), "{text}");
    let _ = std::fs::remove_dir_all(&base);
}

/// 规模探针（默认忽略，手动跑）：5000 张资产 + 100 篇文档（每篇 50 条引用），
/// 打印冷/热扫描耗时与索引缓存体积，供交付报告的性能三行取证。
#[test]
#[ignore = "规模探针，手动运行：cargo test -p fullfold-core --test quiet_gallery -- --ignored --nocapture"]
fn scale_probe_5000_assets() {
    let base = temp_base("scale");
    let root = base.join("quiet-lib");
    let cache = base.join("cache/quiet-gallery.json");
    for i in 0..5000 {
        write(&root.join(format!(".assets/g{}/p{i}.png", i % 20)), b"x");
    }
    for d in 0..100 {
        let mut xml = String::from("<doc>");
        for j in 0..50 {
            let i = (d * 50 + j) % 5000;
            xml.push_str(&format!("<img src=\".assets/g{}/p{i}.png\"/>", i % 20));
        }
        xml.push_str("</doc>");
        write(&root.join(format!("docs/doc{d}.xml")), xml.as_bytes());
    }
    let cold = std::time::Instant::now();
    let first = scan(&root, Some(&cache)).unwrap();
    let cold_ms = cold.elapsed().as_millis();
    let warm = std::time::Instant::now();
    let second = scan(&root, Some(&cache)).unwrap();
    let warm_ms = warm.elapsed().as_millis();
    let cache_bytes = std::fs::metadata(&cache).map(|m| m.len()).unwrap_or(0);
    println!(
        "SCALE_PROBE assets={} groups={} total={} cold_ms={} warm_ms={} parsed_cold={} parsed_warm={} cache_bytes={}",
        first.gallery.uncategorized.len() + first.gallery.groups.iter().map(|g| g.images.len()).sum::<usize>(),
        first.gallery.groups.len(),
        first.gallery.total_images,
        cold_ms,
        warm_ms,
        first.stats.docs_parsed,
        second.stats.docs_parsed,
        cache_bytes
    );
    assert_eq!(first.gallery.total_images, 5000);
    assert_eq!(second.stats.docs_parsed, 0, "热扫描应全部命中增量缓存");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn image_size_reads_common_headers_without_full_decode() {
    let base = temp_base("sizes");
    let file = |name: &str| base.join(name);

    // PNG / JPEG / GIF / BMP：由 image 写出真实文件，再只读头部解析。
    let png = file("a.png");
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        40,
        30,
        image::Rgba([1, 2, 3, 255]),
    ))
    .save_with_format(&png, image::ImageFormat::Png)
    .unwrap();
    assert_eq!(image_size(&png), Some((40, 30)));

    let jpg = file("b.jpg");
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(64, 48, image::Rgb([9, 9, 9])))
        .save_with_format(&jpg, image::ImageFormat::Jpeg)
        .unwrap();
    assert_eq!(image_size(&jpg), Some((64, 48)));

    let gif = file("c.gif");
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        20,
        10,
        image::Rgba([5, 6, 7, 255]),
    ))
    .save_with_format(&gif, image::ImageFormat::Gif)
    .unwrap();
    assert_eq!(image_size(&gif), Some((20, 10)));

    let bmp = file("d.bmp");
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(30, 20, image::Rgb([3, 4, 5])))
        .save_with_format(&bmp, image::ImageFormat::Bmp)
        .unwrap();
    assert_eq!(image_size(&bmp), Some((30, 20)));

    // SVG：width/height 优先，只有 viewBox 时按 viewBox 兜底。
    let svg = file("e.svg");
    std::fs::write(
        &svg,
        br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect/></svg>"#,
    )
    .unwrap();
    assert_eq!(image_size(&svg), Some((320, 180)));
    let view_svg = file("f.svg");
    std::fs::write(
        &view_svg,
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 32"></svg>"#,
    )
    .unwrap();
    assert_eq!(image_size(&view_svg), Some((64, 32)));

    // WebP：手写 VP8X 头（flags + 24 位宽-1 + 24 位高-1）。
    let webp = file("g.webp");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(22u32).to_le_bytes());
    bytes.extend_from_slice(b"WEBPVP8X");
    bytes.extend_from_slice(&10u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes.extend_from_slice(&(255u32.to_le_bytes()[..3])); // 宽 256
    bytes.extend_from_slice(&(127u32.to_le_bytes()[..3])); // 高 128
    std::fs::write(&webp, bytes).unwrap();
    assert_eq!(image_size(&webp), Some((256, 128)));

    // 坏文件 / 非图片：绝不 panic，返回 None。
    let junk = file("h.png");
    std::fs::write(&junk, b"not an image at all").unwrap();
    assert_eq!(image_size(&junk), None);
    assert_eq!(image_size(&base.join("missing.png")), None);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn windows_verbatim_prefix_is_stripped_for_paths_and_text() {
    assert_eq!(
        fullfold_core::quiet_gallery::strip_verbatim_text(r"\\?\C:\notes\Quiet\doc"),
        r"C:\notes\Quiet\doc"
    );
    assert_eq!(
        fullfold_core::quiet_gallery::strip_verbatim_text(r"\\?\UNC\server\share\lib"),
        r"\\server\share\lib"
    );
    let plain = std::path::Path::new("/tmp/quiet");
    assert_eq!(
        fullfold_core::quiet_gallery::strip_verbatim_path(plain),
        plain.to_path_buf()
    );
    // abs_path 用清理后的根拼路径：资源管理器定位与绝对路径引用都不再带 `\\?\`。
    let image = fullfold_core::quiet_gallery::QuietImage {
        rel: ".assets/a.png".into(),
        name: "a.png".into(),
        mtime: 0,
        size: 1,
        width: 1,
        height: 1,
        is_video: false, is_screenshot: false, is_live_photo: false,
        duration_ms: 0,
        favorite: false,
        source_id: String::new(),
        source_folder: String::new(),
        source_tags: Vec::new(),
    };
    let abs = image.abs_path(std::path::Path::new(r"\\?\C:\notes\Quiet"));
    assert!(!abs.to_string_lossy().contains(r"\\?\"), "{abs:?}");
}

#[test]
fn scan_carries_real_pixel_sizes_for_layout() {
    let base = temp_base("dims");
    let root = base.join("quiet-lib");
    let png = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        120,
        80,
        image::Rgba([2, 2, 2, 255]),
    ));
    std::fs::create_dir_all(root.join(".assets")).unwrap();
    png.save_with_format(root.join(".assets/wide.png"), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(root.join(".assets/broken.png"), b"broken").unwrap();
    std::fs::write(
        root.join("doc.xml"),
        br#"<doc><img src=".assets/wide.png"/><img src=".assets/broken.png"/></doc>"#,
    )
    .unwrap();
    let result = scan(&root, None).unwrap();
    let images = &result.gallery.groups[0].images;
    let wide = images.iter().find(|i| i.name == "wide.png").unwrap();
    assert_eq!((wide.width, wide.height), (120, 80));
    assert!((wide.aspect() - 1.5).abs() < 1e-4);
    let broken = images.iter().find(|i| i.name == "broken.png").unwrap();
    assert_eq!((broken.width, broken.height), (0, 0));
    assert_eq!(broken.aspect(), 1.0, "读不到尺寸按正方形兜底");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn local_video_import_is_listed_in_gallery_and_playable() {
    use fullfold_core::{Backend, ImportSource, ScopeFilter, Sort};
    use image::ImageEncoder;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("clip.mp4");
    std::fs::write(&src, b"fake mp4 bytes for fullfold video test").unwrap();
    let poster = tmp.path().join("poster.png");
    let mut png = Vec::new();
    let pixels = [10u8, 20, 30, 255];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&pixels, 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    std::fs::write(&poster, &png).unwrap();
    let library = tmp.path().join("library");
    let backend = fullfold_core::Fullfold::open(&library).unwrap();
    let source = ImportSource::LocalVideo {
        path: src.clone(),
        filename: "clip.mp4".to_string(),
        poster: Some(poster),
        duration_ms: 12_340,
        width: 1920,
        height: 1080,
    };
    let report = backend.import(vec![source], &mut |_| {}).unwrap();
    let id = report.imported_ids.first().cloned().unwrap();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, fullfold_core::ItemKind::Video);
    assert_eq!(item.duration_ms, 12_340);
    assert!(backend
        .original_path(&id)
        .unwrap()
        .to_string_lossy()
        .ends_with("original.mp4"));
    let page = backend
        .query(
            &fullfold_core::Filter {
                scope: Some(ScopeFilter::Gallery),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            20,
        )
        .unwrap();
    assert!(page.items.iter().any(|entry| entry.id == id));
    let duplicate = backend
        .import(vec![ImportSource::LocalVideo {
            path: src,
            filename: "clip.mp4".to_string(),
            poster: None,
            duration_ms: 0,
            width: 0,
            height: 0,
        }], &mut |_| {})
        .unwrap();
    assert_eq!(duplicate.duplicates, 1);
}
