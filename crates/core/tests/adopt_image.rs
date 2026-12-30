//! 正文配图「加入图库」核心语义回归：隔离临时库 + 本机测试服务器（不碰真实图库）。

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::thread;

use fullfold_core::{
    AdoptImageOutcome, ArticleImageState, Backend, CaptureArticle, CaptureImage, CaptureKind,
    CapturePayload, CaptureSource, Fullfold, Item, ItemKind, ItemStatus,
};

fn png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

fn svg_bytes(color: &str) -> Vec<u8> {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="{color}"/></svg>"#
    )
    .into_bytes()
}

struct TestServer {
    base: String,
}

fn spawn_server(routes: HashMap<&'static str, (Vec<u8>, &'static str)>) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = Arc::new(routes);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Ok(reader_stream) = stream.try_clone() else {
                continue;
            };
            let mut reader = BufReader::new(reader_stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) if line == "\r\n" || line == "\n" => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let Some((body, content_type)) = routes.get(path.as_str()) else {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
            let _ = stream.flush();
        }
    });
    TestServer {
        base: format!("http://{addr}"),
    }
}

fn route_map() -> HashMap<&'static str, (Vec<u8>, &'static str)> {
    HashMap::from([
        ("/cover.png", (png_bytes(24, 18, [220, 30, 30, 255]), "image/png")),
        ("/inline.png", (png_bytes(16, 12, [30, 180, 30, 255]), "image/png")),
        ("/shape.svg", (svg_bytes("#3366cc"), "image/svg+xml")),
    ])
}

fn route_map_modified() -> HashMap<&'static str, (Vec<u8>, &'static str)> {
    let mut routes = route_map();
    routes.insert(
        "/inline.png",
        (png_bytes(20, 14, [40, 90, 200, 255]), "image/png"),
    );
    routes
}

fn capture_article(
    backend: &Fullfold,
    server: &TestServer,
    source_url: &str,
    title: &str,
    tags: &[&str],
    refresh: bool,
) -> String {
    let cover = format!("{}/cover.png", server.base);
    let inline = format!("{}/inline.png", server.base);
    let svg = format!("{}/shape.svg", server.base);
    let markdown = format!(
        "# {title}\n\n独特正文短语。\n\n![封面]({cover})\n![内联]({inline})\n![矢量]({svg})\n"
    );
    let html = format!(
        "<html><body><h1>{title}</h1><p>独特正文短语。</p><img src=\"{cover}\"><img src=\"{inline}\"><img src=\"{svg}\"></body></html>"
    );
    let image = |url: String, alt: &str, role: &str| CaptureImage {
        url,
        alt: alt.to_string(),
        caption: String::new(),
        width: 0,
        height: 0,
        role: role.to_string(),
        data_base64: None,
        author: None,
        source_url: None,
        exif: None,
        ..Default::default()
    };
    let payload = CapturePayload {
        video: None,
        refresh,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: source_url.to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("作者甲".to_string()),
            published_at: Some("2026-12-17".to_string()),
            excerpt: Some("文章摘要".to_string()),
            private_url: None,
        },
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
        images: vec![
            image(cover, "封面", "cover"),
            image(inline, "内联", "inline"),
            image(svg, "矢量", "inline"),
        ],
        article: Some(CaptureArticle {
            markdown,
            html,
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert!(report.failed.is_empty(), "捕获不应失败：{:?}", report.failed);
    report.items[0].clone()
}

fn item_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(years) = fs::read_dir(root) else {
        return out;
    };
    for year in years.flatten() {
        if !year.file_type().unwrap().is_dir() {
            continue;
        }
        let name = year.file_name();
        if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            if !month.file_type().unwrap().is_dir() {
                continue;
            }
            for item in fs::read_dir(month.path()).unwrap().flatten() {
                if item.file_name().to_string_lossy().starts_with("cap_")
                    && item.path().join("item.json").is_file()
                {
                    out.push(item.path());
                }
            }
        }
    }
    out.sort();
    out
}

fn dir_of(root: &Path, id: &str) -> PathBuf {
    item_dirs(root)
        .into_iter()
        .find(|dir| {
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
            json["id"] == serde_json::json!(id)
        })
        .unwrap_or_else(|| panic!("找不到条目目录 {id}"))
}

/// 正文内联 PNG 真原图（排除封面路径；派生 SVG 的 `.png` 预览排在后面）。
fn inline_png_dest(article: &Item) -> String {
    let cover = article.cover.as_deref();
    article
        .inline_images
        .iter()
        .map(|image| image.path.clone())
        .filter(|path| Some(path.as_str()) != cover)
        .filter(|path| path.starts_with("files/inline/") && path.ends_with(".png"))
        .nth(0)
        .unwrap_or_else(|| panic!("找不到内联 PNG：{:?}", article.inline_images))
}

/// SVG 派生预览目标与对应原件相对路径。
fn svg_dests(article: &Item, root: &Path) -> (String, String) {
    let dir = dir_of(root, &article.id);
    for image in &article.inline_images {
        if let Some(stem) = image
            .path
            .strip_prefix("files/inline/")
            .and_then(|p| p.strip_suffix(".png"))
        {
            let svg = dir.join("files").join("inline").join(format!("{stem}.svg"));
            if svg.is_file() {
                return (image.path.clone(), format!("files/inline/{stem}.svg"));
            }
        }
    }
    panic!("找不到 SVG 派生配图：{:?}", article.inline_images);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    file_index: u64,
    volume: u64,
    links: u32,
}

#[cfg(windows)]
fn identity(path: &Path) -> FileIdentity {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    struct Info {
        attributes: u32,
        creation: FileTime,
        access: FileTime,
        write: FileTime,
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut c_void, info: *mut Info) -> i32;
    }
    let file = fs::File::open(path).unwrap();
    let mut info = Info {
        attributes: 0,
        creation: FileTime { low: 0, high: 0 },
        access: FileTime { low: 0, high: 0 },
        write: FileTime { low: 0, high: 0 },
        volume: 0,
        size_high: 0,
        size_low: 0,
        links: 0,
        index_high: 0,
        index_low: 0,
    };
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as *mut c_void, &mut info) };
    assert_ne!(ok, 0, "GetFileInformationByHandle 失败：{path:?}");
    FileIdentity {
        file_index: ((info.index_high as u64) << 32) | info.index_low as u64,
        volume: info.volume as u64,
        links: info.links,
    }
}

#[cfg(unix)]
fn identity(path: &Path) -> FileIdentity {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).unwrap();
    FileIdentity {
        file_index: meta.ino(),
        volume: meta.dev(),
        links: meta.nlink() as u32,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fresh_lib() -> (tempfile::TempDir, Fullfold) {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    (tmp, backend)
}

#[test]
fn png_adoption_hard_links_original_and_keeps_inbox_provenance() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(
        &backend,
        &server,
        "https://example.com/post-1",
        "测试文章",
        &["文章标签"],
        false,
    );
    let article = backend.item(&article_id).unwrap();
    assert_eq!(article.kind, ItemKind::Article);
    assert_eq!(article.tags, vec!["文章标签".to_string()]);
    let dest = inline_png_dest(&article);
    let article_file = dir_of(&root, &article_id).join(&dest);
    let before = identity(&article_file);
    assert_eq!(before.links, 1, "文章内联原件初始链接数为 1");

    let statuses = backend
        .article_image_statuses(&article_id, &[dest.clone()])
        .unwrap();
    assert_eq!(
        statuses[0].state,
        ArticleImageState::Available,
        "首次探测应为可用"
    );

    let outcome = backend.adopt_article_image(&article_id, &dest).unwrap();
    let AdoptImageOutcome::Added { id: gallery_id } = outcome else {
        panic!("应新增图库条目：{outcome:?}");
    };
    let gallery = backend.item(&gallery_id).unwrap();
    assert_eq!(gallery.kind, ItemKind::Image);
    assert_eq!(gallery.status, ItemStatus::Inbox, "新图进收件箱");
    assert!(gallery.tags.is_empty(), "不继承文章标签");
    assert!(gallery.folders.is_empty());
    assert_eq!(gallery.source_url, article.source_url, "保留真实来源页");
    assert_eq!(gallery.author, article.author);
    assert_eq!(gallery.published_at, article.published_at);
    assert_eq!(gallery.excerpt, article.excerpt);
    assert_eq!(
        gallery.sha256,
        sha256_hex(&fs::read(&article_file).unwrap())
    );
    assert_eq!(gallery.bytes, fs::metadata(&article_file).unwrap().len());
    assert_eq!(
        gallery.original_filename,
        Path::new(&dest).file_name().unwrap().to_string_lossy()
    );

    let gallery_original = dir_of(&root, &gallery_id)
        .join("files")
        .join(format!("original.{}", gallery.ext));
    assert_eq!(
        fs::read(&gallery_original).unwrap(),
        fs::read(&article_file).unwrap()
    );
    assert_eq!(
        identity(&gallery_original),
        FileIdentity {
            links: before.links + 1,
            ..before
        },
        "同库复用原件：文件标识相同且链接数 +1"
    );
    let after = identity(&article_file);
    assert_eq!(after.links, before.links + 1);
    assert_eq!(after.file_index, before.file_index);
    assert_eq!(after.volume, before.volume);
    assert_eq!(backend.preview_path(&gallery_id).unwrap(), gallery_original);
    assert!(backend.thumbnail(&gallery_id, 512).unwrap().is_file());

    let statuses = backend
        .article_image_statuses(&article_id, &[dest.clone()])
        .unwrap();
    assert_eq!(
        statuses[0].state,
        ArticleImageState::InGallery {
            id: gallery_id.clone()
        }
    );
    let again = backend.adopt_article_image(&article_id, &dest).unwrap();
    assert_eq!(
        again,
        AdoptImageOutcome::AlreadyInGallery {
            id: gallery_id.clone()
        },
        "已有同图不新建"
    );
    assert_eq!(backend.counts().unwrap().all, 2, "只新增一条图库条目");
}

#[test]
fn svg_adoption_links_real_original_and_derived_preview() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(
        &backend,
        &server,
        "https://example.com/post-svg",
        "矢量文章",
        &[],
        false,
    );
    let article = backend.item(&article_id).unwrap();
    let (dest, original_rel) = svg_dests(&article, &root);
    let article_dir = dir_of(&root, &article_id);
    let article_original = article_dir.join(&original_rel);
    let article_preview = article_dir.join(&dest);
    let svg_bytes = fs::read(&article_original).unwrap();
    let preview_bytes = fs::read(&article_preview).unwrap();
    let original_before = identity(&article_original);
    let preview_before = identity(&article_preview);

    let outcome = backend.adopt_article_image(&article_id, &dest).unwrap();
    let AdoptImageOutcome::Added { id } = outcome else {
        panic!("应新增图库条目：{outcome:?}");
    };
    let gallery = backend.item(&id).unwrap();
    assert_eq!(gallery.ext, "svg", "原图扩展名保留 SVG");
    assert_eq!(
        gallery.sha256,
        sha256_hex(&svg_bytes),
        "哈希来自原件字节，不是派生 PNG"
    );
    assert_eq!(gallery.bytes, svg_bytes.len() as u64);
    assert_eq!(gallery.render.as_deref(), Some("files/render.png"));
    let (preview_w, preview_h) = image::image_dimensions(&article_preview).unwrap();
    assert_eq!((gallery.width, gallery.height), (preview_w, preview_h));

    let gallery_dir = dir_of(&root, &id);
    let gallery_original = gallery_dir.join("files").join("original.svg");
    let gallery_preview = gallery_dir.join("files").join("render.png");
    assert_eq!(
        fs::read(&gallery_original).unwrap(),
        svg_bytes,
        "原件不是派生 PNG"
    );
    assert_eq!(fs::read(&gallery_preview).unwrap(), preview_bytes);
    assert_eq!(
        identity(&gallery_original).file_index,
        original_before.file_index
    );
    assert_eq!(
        identity(&gallery_preview).file_index,
        preview_before.file_index
    );
    assert_eq!(
        identity(&gallery_original).links,
        original_before.links + 1
    );
    assert_eq!(identity(&gallery_preview).links, preview_before.links + 1);
    assert_eq!(backend.preview_path(&id).unwrap(), gallery_preview);
    assert!(backend.thumbnail(&id, 256).unwrap().is_file());
}

#[test]
fn second_article_with_same_image_reports_existing_gallery_item() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let a1 = capture_article(&backend, &server, "https://example.com/a1", "文章一", &[], false);
    let a2 = capture_article(&backend, &server, "https://example.com/a2", "文章二", &[], false);
    let item1 = backend.item(&a1).unwrap();
    let item2 = backend.item(&a2).unwrap();
    let dest1 = inline_png_dest(&item1);
    let dest2 = inline_png_dest(&item2);
    let AdoptImageOutcome::Added { id } = backend.adopt_article_image(&a1, &dest1).unwrap() else {
        panic!("首次应新增");
    };
    let outcome = backend.adopt_article_image(&a2, &dest2).unwrap();
    assert_eq!(
        outcome,
        AdoptImageOutcome::AlreadyInGallery { id: id.clone() }
    );
    assert_eq!(
        item_dirs(&root).len(),
        3,
        "只应有 2 篇文章 + 1 条图库图片"
    );

    // 回收站同图：不自动恢复、不新建；恢复后重新命中。
    backend.trash(&[id.clone()]).unwrap();
    let outcome = backend.adopt_article_image(&a1, &dest1).unwrap();
    assert_eq!(
        outcome,
        AdoptImageOutcome::InTrash { id: id.clone() }
    );
    let statuses = backend
        .article_image_statuses(&a1, &[dest1.clone()])
        .unwrap();
    assert_eq!(
        statuses[0].state,
        ArticleImageState::InTrash { id: id.clone() }
    );
    assert_eq!(backend.counts().unwrap().all, 2, "不应新建重复条目");
    let trashed = backend.item(&id).unwrap();
    assert!(trashed.deleted_at.is_some(), "未自动恢复");
    backend.restore(&[id.clone()]).unwrap();
    assert_eq!(
        backend.adopt_article_image(&a1, &dest1).unwrap(),
        AdoptImageOutcome::AlreadyInGallery { id: id.clone() }
    );
}

#[test]
fn concurrent_adoption_creates_only_one_entry() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id =
        capture_article(&backend, &server, "https://example.com/conc", "并发", &[], false);
    let article = backend.item(&article_id).unwrap();
    let dest = inline_png_dest(&article);
    let backend = Arc::new(backend);
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let backend = backend.clone();
        let barrier = barrier.clone();
        let article_id = article_id.clone();
        let dest = dest.clone();
        handles.push(thread::spawn(move || {
            barrier.wait();
            backend.adopt_article_image(&article_id, &dest).unwrap()
        }));
    }
    let outcomes: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let added = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, AdoptImageOutcome::Added { .. }))
        .count();
    let existing = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, AdoptImageOutcome::AlreadyInGallery { .. }))
        .count();
    assert_eq!((added, existing), (1, 1), "并发只能新增一条：{outcomes:?}");
    assert_eq!(item_dirs(&root).len(), 2, "只有文章 + 1 条图库条目");
}

#[test]
fn bidirectional_trash_restore_purge_and_reopen_keep_both_sides() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(&backend, &server, "https://example.com/bi", "双向", &[], false);
    let article = backend.item(&article_id).unwrap();
    let dest = inline_png_dest(&article);
    let article_file = dir_of(&root, &article_id).join(&dest);
    let bytes = fs::read(&article_file).unwrap();
    let AdoptImageOutcome::Added { id } = backend.adopt_article_image(&article_id, &dest).unwrap() else {
        panic!("应新增");
    };
    let gallery_file = dir_of(&root, &id).join("files").join("original.png");

    // 图库回收站 → 文章侧仍可读；恢复后仍同文件。
    backend.trash(&[id.clone()]).unwrap();
    assert_eq!(fs::read(&article_file).unwrap(), bytes);
    backend.restore(&[id.clone()]).unwrap();
    assert_eq!(
        identity(&gallery_file).file_index,
        identity(&article_file).file_index
    );

    // 文章进回收站 → 图库仍可预览/缩略图；不能从回收站文章再加入。
    backend.trash(&[article_id.clone()]).unwrap();
    assert_eq!(backend.preview_path(&id).unwrap(), gallery_file);
    assert!(backend.thumbnail(&id, 512).unwrap().is_file());
    let blocked = backend.adopt_article_image(&article_id, &dest);
    assert!(blocked.is_err(), "回收站文章不能加入图库");
    assert!(blocked.unwrap_err().to_string().contains("回收站"));
    backend.restore(&[article_id.clone()]).unwrap();

    // 重开库（删索引后重建）仍能定位与去重。
    drop(backend);
    let _ = fs::remove_file(root.join(".fullfold").join("index.db"));
    let _ = fs::remove_file(root.join(".fullfold").join("index.db-wal"));
    let _ = fs::remove_file(root.join(".fullfold").join("index.db-shm"));
    let reopened = Fullfold::open(&root).unwrap();
    assert_eq!(reopened.item(&id).unwrap().sha256, sha256_hex(&bytes));
    assert_eq!(
        reopened.adopt_article_image(&article_id, &dest).unwrap(),
        AdoptImageOutcome::AlreadyInGallery { id: id.clone() }
    );

    // 图库彻底删除 → 文章原件仍在。
    reopened.trash(&[id.clone()]).unwrap();
    reopened.purge(&[id.clone()]).unwrap();
    assert!(!gallery_file.exists());
    assert_eq!(fs::read(&article_file).unwrap(), bytes);
    assert_eq!(
        reopened
            .article_image_statuses(&article_id, &[dest.clone()])
            .unwrap()[0]
            .state,
        ArticleImageState::Available
    );

    // 重新加入后把文章彻底删除 → 图库原件仍在。
    let AdoptImageOutcome::Added { id: second } =
        reopened.adopt_article_image(&article_id, &dest).unwrap()
    else {
        panic!("应再次新增");
    };
    let second_file = dir_of(&root, &second).join("files").join("original.png");
    reopened.trash(&[article_id.clone()]).unwrap();
    reopened.purge(&[article_id.clone()]).unwrap();
    assert!(!article_file.exists());
    assert_eq!(fs::read(&second_file).unwrap(), bytes);
    assert!(reopened.thumbnail(&second, 512).unwrap().is_file());
    assert_eq!(reopened.preview_path(&second).unwrap(), second_file);

    // 两侧都删除后物理文件才释放。
    reopened.trash(&[second.clone()]).unwrap();
    reopened.purge(&[second.clone()]).unwrap();
    assert!(!second_file.exists());
    assert_eq!(item_dirs(&root).len(), 0);
    drop(tmp);
}

#[test]
fn explicit_save_copy_creates_independent_files_and_rechecks_dedup() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(&backend, &server, "https://example.com/copy", "副本", &[], false);
    let article = backend.item(&article_id).unwrap();
    let (dest, original_rel) = svg_dests(&article, &root);
    let article_dir = dir_of(&root, &article_id);
    let article_original = article_dir.join(&original_rel);
    let article_preview = article_dir.join(&dest);
    let original_before = identity(&article_original);
    let preview_before = identity(&article_preview);

    let outcome = backend.save_article_image_copy(&article_id, &dest).unwrap();
    let AdoptImageOutcome::Added { id: copied } = outcome else {
        panic!("显式副本应新增：{outcome:?}");
    };
    let copied_dir = dir_of(&root, &copied);
    let copied_original = copied_dir.join("files").join("original.svg");
    let copied_preview = copied_dir.join("files").join("render.png");
    assert_eq!(
        fs::read(&copied_original).unwrap(),
        fs::read(&article_original).unwrap()
    );
    assert_eq!(
        fs::read(&copied_preview).unwrap(),
        fs::read(&article_preview).unwrap()
    );
    assert_ne!(
        identity(&copied_original).file_index,
        original_before.file_index,
        "副本必须独立于原件"
    );
    assert_ne!(
        identity(&copied_preview).file_index,
        preview_before.file_index,
        "派生预览也必须独立复制"
    );
    assert_eq!(
        identity(&article_original).links,
        original_before.links,
        "文章侧链接数不受影响"
    );
    assert_eq!(
        identity(&copied_original).links,
        1,
        "独立副本不增加文章原件链接数"
    );

    // 再点「保存副本」：重新校验后命中同一 SHA-256，不产生重复。
    let again = backend.save_article_image_copy(&article_id, &dest).unwrap();
    assert_eq!(
        again,
        AdoptImageOutcome::AlreadyInGallery { id: copied }
    );
}

#[test]
fn refresh_recrawl_keeps_shared_original_and_new_content_adopts_cleanly() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id =
        capture_article(&backend, &server, "https://example.com/refresh", "重抓", &[], false);
    let article = backend.item(&article_id).unwrap();
    let dest = inline_png_dest(&article);
    let article_dir = dir_of(&root, &article_id);
    let article_file = article_dir.join(&dest);
    let old_bytes = fs::read(&article_file).unwrap();
    let AdoptImageOutcome::Added { id } = backend.adopt_article_image(&article_id, &dest).unwrap() else {
        panic!("应新增");
    };
    let gallery_file = dir_of(&root, &id).join("files").join("original.png");
    let before = identity(&article_file);
    let gallery_before = identity(&gallery_file);
    assert_eq!(before.links, 2, "文章与图库共用同一原件");

    // 同内容强制重抓：不重写已有内联原件，共享文件标识与链接数不变。
    let refreshed_id = capture_article(
        &backend,
        &server,
        "https://example.com/refresh",
        "重抓",
        &[],
        true,
    );
    assert_eq!(refreshed_id, article_id, "强制重抓原地更新");
    assert_eq!(
        identity(&article_file),
        before,
        "文章侧文件标识/链接数不变"
    );
    assert_eq!(
        identity(&gallery_file),
        gallery_before,
        "图库侧共享原件不变"
    );
    assert_eq!(
        backend.adopt_article_image(&article_id, &dest).unwrap(),
        AdoptImageOutcome::AlreadyInGallery { id: id.clone() }
    );

    // 文章侧发行新内容重抓：新图写新文件，旧共享原件与图库条目原样保留。
    let changed = spawn_server(route_map_modified());
    let changed_id = capture_article(
        &backend,
        &changed,
        "https://example.com/refresh",
        "重抓",
        &[],
        true,
    );
    assert_eq!(changed_id, article_id, "变更内容也原地刷新同一文章");
    assert!(article_file.is_file(), "旧内联文件保留，不被重抓删除");
    assert_eq!(fs::read(&article_file).unwrap(), old_bytes);
    assert_eq!(
        identity(&gallery_file),
        gallery_before,
        "重抓不改写图库共享原件"
    );
    assert_eq!(fs::read(&gallery_file).unwrap(), old_bytes);
    let updated = backend.item(&article_id).unwrap();
    let new_dest = inline_png_dest(&updated);
    assert_ne!(new_dest, dest, "内容变化生成新的 <sha8> 路径");
    let new_file = article_dir.join(&new_dest);
    assert!(new_file.is_file());
    let new_bytes = fs::read(&new_file).unwrap();
    assert_ne!(new_bytes, old_bytes);
    assert_eq!(
        fs::read(&gallery_file).unwrap(),
        old_bytes,
        "新内容不覆盖共享原件"
    );
    let AdoptImageOutcome::Added { id: new_id } =
        backend.adopt_article_image(&article_id, &new_dest).unwrap()
    else {
        panic!("新图应可独立加入");
    };
    assert_ne!(new_id, id);
    let new_gallery_file = dir_of(&root, &new_id).join("files").join("original.png");
    assert_eq!(fs::read(&new_gallery_file).unwrap(), new_bytes);
    assert_eq!(
        identity(&new_gallery_file).file_index,
        identity(&new_file).file_index
    );
}

#[test]
fn invalid_missing_and_orphan_inputs_report_clear_errors_without_residue() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(&backend, &server, "https://example.com/bad", "异常", &[], false);
    let article = backend.item(&article_id).unwrap();
    let dest = inline_png_dest(&article);
    let (svg_dest, svg_original_rel) = svg_dests(&article, &root);
    let article_dir = dir_of(&root, &article_id);
    let dirs_before = item_dirs(&root).len();

    for bad in [
        "../escape.png",
        "https://example.com/a.png",
        "data:image/png;base64,AAAA",
        "files/../outside.png",
        "files/snapshot.html",
        "files/inline/../cover.png",
        "files/inline/../../x.png",
        "C:/Windows/win.ini",
    ] {
        let err = backend
            .adopt_article_image(&article_id, bad)
            .unwrap_err()
            .to_string();
        assert!(!err.is_empty(), "必须给出明确原因：{bad}");
        let status = backend
            .article_image_statuses(&article_id, &[bad.to_string()])
            .unwrap();
        assert!(matches!(status[0].state, ArticleImageState::Unusable { .. }));
    }
    assert_eq!(
        item_dirs(&root).len(),
        dirs_before,
        "非法目标不留任何新条目"
    );

    // 非文章条目拒绝。
    let AdoptImageOutcome::Added { id: gallery_id } =
        backend.adopt_article_image(&article_id, &dest).unwrap()
    else {
        panic!("应新增");
    };
    assert!(backend.adopt_article_image(&gallery_id, &dest).is_err());

    // 缺图：状态明确不可用，加入失败且无残留。
    fs::remove_file(article_dir.join(&dest)).unwrap();
    let status = backend
        .article_image_statuses(&article_id, &[dest.clone()])
        .unwrap();
    let ArticleImageState::Unusable { reason } = &status[0].state else {
        panic!("缺图必须不可用：{status:?}");
    };
    assert!(
        reason.contains("缺失") || reason.contains("找不到"),
        "缺图提示要明确：{reason}"
    );
    let before = item_dirs(&root).len();
    assert!(backend.adopt_article_image(&article_id, &dest).is_err());
    assert_eq!(item_dirs(&root).len(), before, "失败无残留");

    // 无法确认原图：8 位哈希命名的派生 PNG 缺少匹配的文件名哈希，绝不把 PNG 当原图。
    fs::remove_file(article_dir.join(&svg_original_rel)).unwrap();
    let status = backend
        .article_image_statuses(&article_id, &[svg_dest.clone()])
        .unwrap();
    let ArticleImageState::Unusable { reason } = &status[0].state else {
        panic!("无法确认原图必须不可用：{status:?}");
    };
    assert!(reason.contains("无法确认原图，未加入图库"), "提示必须准确说明无法确认原图：{reason}");
    let before = item_dirs(&root).len();
    let err = backend
        .adopt_article_image(&article_id, &svg_dest)
        .unwrap_err()
        .to_string();
    assert!(err.contains("无法确认原图，未加入图库"), "{err}");
    assert_eq!(item_dirs(&root).len(), before, "不合法派生图不留残留");
}

#[test]
fn symlink_escape_is_rejected_when_supported() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(&backend, &server, "https://example.com/link", "链接", &[], false);
    let article = backend.item(&article_id).unwrap();
    let dest = inline_png_dest(&article);
    let article_dir = dir_of(&root, &article_id);
    let target = article_dir.join(&dest);
    let outside = root.join("outside.png");
    fs::write(&outside, fs::read(&target).unwrap()).unwrap();
    fs::remove_file(&target).unwrap();
    let link_result = {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &target)
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(&outside, &target)
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(std::io::Error::other("unsupported"))
        }
    };
    if link_result.is_err() {
        eprintln!("skip symlink escape test: 当前环境无权创建符号链接");
        return;
    }
    let status = backend
        .article_image_statuses(&article_id, &[dest.clone()])
        .unwrap();
    let ArticleImageState::Unusable { reason } = &status[0].state else {
        panic!("逃逸链接必须不可用：{status:?}");
    };
    assert!(
        reason.contains("符号链接") || reason.contains("越界"),
        "{reason}"
    );
    let before = item_dirs(&root).len();
    let err = backend
        .adopt_article_image(&article_id, &dest)
        .unwrap_err()
        .to_string();
    assert!(err.contains("符号链接") || err.contains("越界"), "{err}");
    assert_eq!(item_dirs(&root).len(), before, "逃逸链接不留残留");
}


fn write_legacy_cover_article(root: &Path, id: &str, png: &[u8], source_url: &str) -> PathBuf {
    let dir = root.join("2026").join("2026-12").join(id);
    fs::create_dir_all(dir.join("files")).unwrap();
    let content = "# 旧版 PNG 文章\n\n![封面](files/cover.png)\n";
    fs::write(dir.join("files/content.md"), content.as_bytes()).unwrap();
    fs::write(dir.join("files/cover.png"), png).unwrap();
    fs::write(
        dir.join("files/snapshot.html"),
        b"<!doctype html><html><head><meta charset=\"utf-8\"><title>\xe6\x97\xa7\xe7\x89\x88</title></head><body><img src=\"cover.png\"></body></html>",
    )
    .unwrap();
    let item = serde_json::json!({
        "schema_version": 1,
        "id": id,
        "title": "旧版 PNG 文章",
        "note": "",
        "tags": [],
        "folders": [],
        "favorite": false,
        "kind": "article",
        "status": "inbox",
        "added_at": "2026-12-17T00:00:00.000Z",
        "original_filename": "content.md",
        "ext": "md",
        "bytes": content.len(),
        "width": 560,
        "height": 420,
        "sha256": sha256_hex(content.as_bytes()),
        "palette": [],
        "source_path": null,
        "source_url": source_url,
        "author": null,
        "published_at": null,
        "excerpt": null,
        "reading_min": 1,
        "duration_ms": 0,
        "platform": null,
        "media_url": null,
        "expected_bytes": null,
        "video_file": null,
        "videos": [],
        "cover": "files/cover.png",
        "inline_images": [{"path": "files/cover.png", "width": 560, "height": 420}],
        "image_widths": {},
        "site_icon": null,
        "render": null,
        "read": false,
        "read_progress": 0.0,
        "highlights": [],
        "failed_images": [],
        "failed_images_dismissed": false,
        "deleted_at": null
    });
    fs::write(
        dir.join("item.json"),
        serde_json::to_vec_pretty(&item).unwrap(),
    )
    .unwrap();
    dir
}

fn png_article_payload(source_url: &str, remote: &str, title: &str, refresh: bool) -> CapturePayload {
    let markdown = format!("# {title}\n\n![大图]({remote})\n");
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body><figure><img src=\"{remote}\" width=\"560\" height=\"420\"></figure></body></html>"
    );
    CapturePayload {
        video: None,
        refresh,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: source_url.to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("作者甲".to_string()),
            published_at: Some("2026-12-17".to_string()),
            excerpt: Some("大图摘要".to_string()),
            private_url: None,
        },
        tags: Vec::new(),
        images: vec![CaptureImage {
            url: remote.to_string(),
            alt: "大图".to_string(),
            caption: String::new(),
            width: 560,
            height: 420,
            role: "cover".to_string(),
            data_base64: None,
            author: None,
            source_url: None,
            exif: None,
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown,
            html,
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    }
}

#[test]
fn normal_png_cover_and_body_capture_uses_content_verified_name_and_adopts() {
    let large = png_bytes(560, 420, [30, 110, 200, 255]);
    let server = spawn_server(HashMap::from([("/large.png", (large.clone(), "image/png"))]));
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let remote = format!("{}/large.png", server.base);
    let payload = png_article_payload("https://example.com/png-large", &remote, "大尺寸 PNG", false);
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    assert!(report.failed.is_empty(), "{report:?}");
    let article_id = report.items[0].clone();
    let dir = dir_of(&root, &article_id);
    let sha = sha256_hex(&large);
    let sha8 = &sha[..8];
    let rel = format!("files/inline/{sha8}.png");

    let item = backend.item(&article_id).unwrap();
    assert_eq!(item.cover.as_deref(), Some(rel.as_str()));
    assert_eq!((item.width, item.height), (560, 420));
    assert_eq!(item.inline_images.len(), 1);
    assert_eq!(item.inline_images[0].path, rel);

    let article_file = dir.join(&rel);
    assert_eq!(fs::read(&article_file).unwrap(), large);
    assert!(!dir.join("files/cover.png").exists(), "不得另存固定名 cover.png");
    let inline_names: Vec<String> = fs::read_dir(dir.join("files/inline"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(inline_names, vec![format!("{sha8}.png")], "封面与正文共用单份字节");

    let markdown = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(markdown.contains(&format!("![大图]({rel})")), "{markdown}");
    assert!(!markdown.contains(&remote), "{markdown}");
    let snapshot = fs::read_to_string(dir.join("files/snapshot.html")).unwrap();
    assert!(snapshot.contains(&format!("src=\"inline/{sha8}.png\"")), "{snapshot}");
    assert!(!snapshot.contains("files/inline/"), "{snapshot}");
    assert!(!snapshot.contains(&remote), "{snapshot}");

    let statuses = backend
        .article_image_statuses(&article_id, &[rel.clone()])
        .unwrap();
    assert_eq!(statuses[0].state, ArticleImageState::Available, "{statuses:?}");

    let before = identity(&article_file);
    let AdoptImageOutcome::Added { id: gallery_id } =
        backend.adopt_article_image(&article_id, &rel).unwrap()
    else {
        panic!("普通 PNG 封面兼正文应可加入图库");
    };
    let gallery = backend.item(&gallery_id).unwrap();
    assert_eq!(gallery.ext, "png");
    assert_eq!(gallery.sha256, sha);
    assert_eq!(gallery.bytes, large.len() as u64);
    assert_eq!(gallery.original_filename, format!("{sha8}.png"));
    let gallery_file = dir_of(&root, &gallery_id).join("files/original.png");
    assert_eq!(fs::read(&gallery_file).unwrap(), large);
    let after = identity(&gallery_file);
    assert_eq!(after.file_index, before.file_index, "同库硬链接共用原件");
    assert_eq!(after.volume, before.volume);
    assert_eq!(after.links, before.links + 1);
    assert_eq!(
        backend.adopt_article_image(&article_id, &rel).unwrap(),
        AdoptImageOutcome::AlreadyInGallery {
            id: gallery_id.clone()
        }
    );

    // 显式副本：彻底移除图库条目后改走副本，文章原件保持不变、副本独立。
    backend.trash(&[gallery_id.clone()]).unwrap();
    backend.purge(&[gallery_id.clone()]).unwrap();
    assert_eq!(identity(&article_file).links, before.links);
    let AdoptImageOutcome::Added { id: copy_id } =
        backend.save_article_image_copy(&article_id, &rel).unwrap()
    else {
        panic!("显式副本应新增条目");
    };
    let copy_file = dir_of(&root, &copy_id).join("files/original.png");
    assert_eq!(fs::read(&copy_file).unwrap(), large);
    assert_eq!(identity(&copy_file).links, 1, "副本独立不共用");
    assert_ne!(identity(&copy_file).file_index, before.file_index);
    assert_eq!(identity(&article_file).links, before.links);

    // 原件删除反例：真实缺文件必须明确报缺失，不得误判为无法确认原图或静默另存。
    fs::remove_file(&article_file).unwrap();
    let status = backend
        .article_image_statuses(&article_id, &[rel.clone()])
        .unwrap();
    let ArticleImageState::Unusable { reason } = &status[0].state else {
        panic!("原件删除后必须不可用：{status:?}");
    };
    assert!(reason.contains("缺失"), "真实缺文件提示：{reason}");
    assert!(!reason.contains("无法确认原图"), "不得误报无法确认原图：{reason}");
    let dirs_before = item_dirs(&root).len();
    let err = backend
        .adopt_article_image(&article_id, &rel)
        .unwrap_err()
        .to_string();
    assert!(err.contains("缺失"), "{err}");
    assert!(!err.contains("无法确认原图"), "{err}");
    assert_eq!(item_dirs(&root).len(), dirs_before, "缺原件不得新增条目或静默另存");
    assert!(fs::read_dir(dir.join("files/inline")).unwrap().flatten().count() == 0);
}

#[test]
fn legacy_cover_png_without_reliable_evidence_is_rejected_and_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let png = png_bytes(560, 420, [80, 40, 160, 255]);
    let source_url = "https://example.com/legacy-png";
    let dir = write_legacy_cover_article(&root, "cap_legacy_cover_png", &png, source_url);
    let cover_file = dir.join("files/cover.png");
    let item_before = fs::read(dir.join("item.json")).unwrap();
    let backend = Fullfold::open(&root).unwrap();
    let article_id = "cap_legacy_cover_png".to_string();
    let dest = "files/cover.png".to_string();

    let statuses = backend
        .article_image_statuses(&article_id, &[dest.clone()])
        .unwrap();
    let ArticleImageState::Unusable { reason } = &statuses[0].state else {
        panic!("旧版固定名 cover.png 无可靠证据必须不可用：{statuses:?}");
    };
    assert!(reason.contains("无法确认原图，未加入图库"), "{reason}");
    assert!(!reason.contains("移动或删除"), "{reason}");

    let dirs_before = item_dirs(&root).len();
    let err = backend
        .adopt_article_image(&article_id, &dest)
        .unwrap_err()
        .to_string();
    assert!(err.contains("无法确认原图，未加入图库"), "{err}");
    let copy_err = backend
        .save_article_image_copy(&article_id, &dest)
        .unwrap_err()
        .to_string();
    assert!(copy_err.contains("无法确认原图，未加入图库"), "{copy_err}");
    assert_eq!(item_dirs(&root).len(), dirs_before, "旧库不得新增条目或静默另存");
    assert_eq!(backend.counts().unwrap().all, 1);
    assert_eq!(fs::read(&cover_file).unwrap(), png, "旧库文件原样保留");
    assert_eq!(fs::read(dir.join("item.json")).unwrap(), item_before);
    assert!(!dir.join("files/inline").exists(), "旧库不被改写布局");
}

#[test]
fn recapture_legacy_png_article_reuses_bytes_and_enables_adoption() {
    let png = png_bytes(560, 420, [20, 140, 90, 255]);
    let source_url = "https://example.com/legacy-refresh";
    let server = spawn_server(HashMap::from([("/large.png", (png.clone(), "image/png"))]));
    let remote = format!("{}/large.png", server.base);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let article_id = "cap_legacy_png_refresh".to_string();
    let dir = write_legacy_cover_article(&root, &article_id, &png, source_url);
    let legacy_file = dir.join("files/cover.png");
    let before = identity(&legacy_file);
    assert_eq!(before.links, 1);
    let backend = Fullfold::open(&root).unwrap();

    let report = backend
        .save_capture(
            &png_article_payload(source_url, &remote, "重抓 PNG", true),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.duplicates, 1, "强制重抓原地刷新：{report:?}");
    assert_eq!(report.items, vec![article_id.clone()]);

    let sha = sha256_hex(&png);
    let sha8 = &sha[..8];
    let rel = format!("files/inline/{sha8}.png");
    let new_file = dir.join(&rel);
    assert!(new_file.is_file(), "重抓后应落到内容校验命名");
    assert!(!legacy_file.exists(), "旧 cover.png 应改名复用，不保留重复字节");
    let after = identity(&new_file);
    assert_eq!(after.file_index, before.file_index, "改名复用同一文件，不重复保存字节");
    assert_eq!(after.links, 1);
    let inline_names: Vec<String> = fs::read_dir(dir.join("files/inline"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(inline_names, vec![format!("{sha8}.png")]);

    let item = backend.item(&article_id).unwrap();
    assert_eq!(item.cover.as_deref(), Some(rel.as_str()));
    assert_eq!(item.inline_images[0].path, rel);
    let markdown = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(markdown.contains(&format!("![大图]({rel})")), "{markdown}");
    assert!(!markdown.contains("files/cover.png"), "{markdown}");
    let snapshot = fs::read_to_string(dir.join("files/snapshot.html")).unwrap();
    assert!(snapshot.contains(&format!("src=\"inline/{sha8}.png\"")), "{snapshot}");
    assert!(!snapshot.contains("cover.png"), "{snapshot}");

    let statuses = backend
        .article_image_statuses(&article_id, &[rel.clone()])
        .unwrap();
    assert_eq!(statuses[0].state, ArticleImageState::Available, "{statuses:?}");
    let AdoptImageOutcome::Added { id } =
        backend.adopt_article_image(&article_id, &rel).unwrap()
    else {
        panic!("重抓后的普通 PNG 应可加入图库");
    };
    let gallery_file = dir_of(&root, &id).join("files/original.png");
    assert_eq!(identity(&gallery_file).file_index, before.file_index);
    assert_eq!(identity(&gallery_file).links, 2);
}


#[test]
fn recapture_does_not_overwrite_existing_same_name_png_and_rejects_mismatch() {
    let large = png_bytes(560, 420, [70, 120, 180, 255]);
    let sentinel = png_bytes(4, 3, [250, 10, 10, 255]);
    let server = spawn_server(HashMap::from([("/large.png", (large.clone(), "image/png"))]));
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let remote = format!("{}/large.png", server.base);
    let source_url = "https://example.com/png-no-overwrite";
    let payload = png_article_payload(source_url, &remote, "不覆盖同名", false);
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    let article_id = report.items[0].clone();
    let dir = dir_of(&root, &article_id);
    let rel = format!("files/inline/{}.png", &sha256_hex(&large)[..8]);
    let target = dir.join(&rel);
    assert_eq!(fs::read(&target).unwrap(), large);

    // 已有同名文件被替换为异内容：强制重抓不得覆盖它，也不能把它当作可信原图。
    fs::write(&target, &sentinel).unwrap();
    let before = identity(&target);
    let refreshed = backend
        .save_capture(
            &png_article_payload(source_url, &remote, "不覆盖同名", true),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(refreshed.duplicates, 1, "{refreshed:?}");
    assert_eq!(fs::read(&target).unwrap(), sentinel, "已有同名文件不得覆盖");
    let after = identity(&target);
    assert_eq!(after.file_index, before.file_index);
    assert_eq!(after.links, before.links);

    let statuses = backend
        .article_image_statuses(&article_id, &[rel.clone()])
        .unwrap();
    let ArticleImageState::Unusable { reason } = &statuses[0].state else {
        panic!("同名异内容必须无法确认原图：{statuses:?}");
    };
    assert!(reason.contains("无法确认原图，未加入图库"), "{reason}");
    let dirs_before = item_dirs(&root).len();
    let err = backend
        .adopt_article_image(&article_id, &rel)
        .unwrap_err()
        .to_string();
    assert!(err.contains("无法确认原图，未加入图库"), "{err}");
    assert_eq!(item_dirs(&root).len(), dirs_before);
    assert_eq!(backend.counts().unwrap().all, 1);
}
