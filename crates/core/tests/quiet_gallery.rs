//! Quiet 图库扫描的集成测试：真实临时库文件，覆盖引用提取、多文档共用、
//! 未归类兜底、截断与 mtime 增量缓存。

use std::path::{Path, PathBuf};

use fullfold_core::quiet_gallery::{scan, IMAGE_LIMIT, IMAGE_LIMIT as LIMIT};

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

    let result = scan(&root, Some(&cache), IMAGE_LIMIT).unwrap();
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
    assert!(!gallery.truncated);

    // 缓存文件真实落盘，且第二次扫描零解析（mtime+大小未变）。
    assert!(cache.is_file(), "索引缓存应写入调用方给出的路径");
    let again = scan(&root, Some(&cache), IMAGE_LIMIT).unwrap();
    assert!(again.stats.cache_loaded);
    assert_eq!(again.stats.docs_parsed, 0);
    assert_eq!(again.gallery.groups, gallery.groups);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn truncation_and_limit_flag_are_explicit() {
    let base = temp_base("limit");
    let root = base.join("quiet-lib");
    for i in 0..7 {
        write(&root.join(format!(".assets/p{i}.png")), b"x");
    }
    let result = scan(&root, None, 5).unwrap();
    assert!(result.gallery.truncated);
    assert_eq!(result.gallery.images_found, 7);
    assert_eq!(result.gallery.total_images, 5);
    assert_eq!(result.gallery.uncategorized.len(), 5);
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(LIMIT, 5000, "默认上限固定为 5000 张");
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
    let first = scan(&root, Some(&cache), IMAGE_LIMIT).unwrap();
    assert_eq!(first.stats.docs_parsed, 2);
    // 等一毫秒确保 mtime 变化可被观察到。
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&root.join("two.xml"), br#"<img src=".assets/a.png"/>"#.as_ref());
    let second = scan(&root, Some(&cache), IMAGE_LIMIT).unwrap();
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
    let err = scan(&base.join("no-such-lib"), None, IMAGE_LIMIT).unwrap_err();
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
    let first = scan(&root, Some(&cache), IMAGE_LIMIT).unwrap();
    let cold_ms = cold.elapsed().as_millis();
    let warm = std::time::Instant::now();
    let second = scan(&root, Some(&cache), IMAGE_LIMIT).unwrap();
    let warm_ms = warm.elapsed().as_millis();
    let cache_bytes = std::fs::metadata(&cache).map(|m| m.len()).unwrap_or(0);
    println!(
        "SCALE_PROBE assets={} groups={} total={} cold_ms={} warm_ms={} parsed_cold={} parsed_warm={} cache_bytes={}",
        first.gallery.images_found,
        first.gallery.groups.len(),
        first.gallery.total_images,
        cold_ms,
        warm_ms,
        first.stats.docs_parsed,
        second.stats.docs_parsed,
        cache_bytes
    );
    assert!(!first.gallery.truncated);
    assert_eq!(first.gallery.total_images, 5000);
    assert_eq!(second.stats.docs_parsed, 0, "热扫描应全部命中增量缓存");
    let _ = std::fs::remove_dir_all(&base);
}
