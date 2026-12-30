//! 图库评分、正文配图目录、多出处与删除隔离的核心语义回归（临时隔离库，不碰真实数据）。

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use sha2::Digest;

use fullfold_core::{
    AdoptImageOutcome, Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload,
    CaptureSource, Filter, Fullfold, Item, ItemKind, Patch, RatingFilter, ScopeFilter, Sort,
};

fn png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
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
        ("/second.png", (png_bytes(18, 14, [20, 60, 220, 255]), "image/png")),
    ])
}

fn capture_article(
    backend: &Fullfold,
    server: &TestServer,
    source_url: &str,
    title: &str,
    author: &str,
) -> String {
    let cover = format!("{}/cover.png", server.base);
    let inline = format!("{}/inline.png", server.base);
    let second = format!("{}/second.png", server.base);
    let markdown = format!(
        "# {title}\n\n第一段正文。\n\n![封面]({cover})\n\n![内联]({inline})\n\n![第二张]({second})\n"
    );
    let html = format!(
        "<html><body><h1>{title}</h1><p>第一段正文。</p><img src=\"{cover}\"><img src=\"{inline}\"><img src=\"{second}\"></body></html>"
    );
    let image = |url: String, alt: &str, role: &str| CaptureImage {
        url,
        alt: alt.to_string(),
        caption: String::new(),
        width: 0,
        height: 0,
        role: role.to_string(),
        data_base64: None,
        preview_data_base64: None,
        fallback_urls: Vec::new(),
        author: None,
        source_url: None,
        published_at: None,
        exif: None,
        live_video_url: None,
        live_video_data_base64: None,
    };
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: source_url.to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some(author.to_string()),
            published_at: Some("2026-12-17".to_string()),
            excerpt: Some("文章摘要".to_string()),
            private_url: None,
        },
        tags: Vec::new(),
        images: vec![
            image(cover, "封面", "cover"),
            image(inline, "内联", "inline"),
            image(second, "第二张", "inline"),
        ],
        article: Some(CaptureArticle {
            markdown,
            html,
            text: String::new(),
            reading_min: 0,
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

fn dest_for(article: &Item, filename: &str) -> String {
    let (w, h) = match filename {
        "cover.png" => (24, 18),
        "inline.png" => (16, 12),
        "second.png" => (18, 14),
        other => panic!("未知测试配图 {other}"),
    };
    article
        .inline_images
        .iter()
        .find(|image| image.width == w && image.height == h)
        .map(|image| image.path.clone())
        .unwrap_or_else(|| panic!("找不到配图 {filename}：{:?}", article.inline_images))
}

fn fresh_lib() -> (tempfile::TempDir, Fullfold) {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    (tmp, backend)
}

fn query_ids(backend: &Fullfold, filter: Filter) -> Vec<String> {
    let mut ids: Vec<String> = backend
        .query(&filter, Sort::AddedDesc, 0, 100)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect();
    ids.sort();
    ids
}

#[test]
fn rating_persists_clears_validates_and_preserves_unknown_fields() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(&backend, &server, "https://example.com/r1", "评分文章", "作者甲");
    let article = backend.item(&article_id).unwrap();
    let dest = dest_for(&article, "inline.png");
    let AdoptImageOutcome::Added { id } = backend.adopt_article_image(&article_id, &dest).unwrap()
    else {
        panic!("应新增图库条目");
    };

    // 注入未知字段，模拟新版本或其它模块写入的额外元数据。
    let dir = dir_of(&root, &id);
    let json_path = dir.join("item.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    value["future_field"] = serde_json::json!({"floor": 2});
    fs::write(&json_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    // 重新打开让缓存重新读取 item.json。
    drop(backend);
    let backend = Fullfold::open(&root).unwrap();

    let invalid = backend.patch(
        &id,
        &Patch {
            rating: Some(6),
            ..Default::default()
        },
    );
    assert!(invalid.is_err(), "超过 5 星必须拒绝");

    let updated = backend
        .patch(
            &id,
            &Patch {
                rating: Some(4),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.rating, 4);
    let disk: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    assert_eq!(disk["rating"], serde_json::json!(4));
    assert_eq!(
        disk["future_field"],
        serde_json::json!({"floor": 2}),
        "写回评分不得丢失未知字段"
    );
    assert!(!disk["sources"].as_array().unwrap().is_empty());

    drop(backend);
    let backend = Fullfold::open(&root).unwrap();
    assert_eq!(backend.item(&id).unwrap().rating, 4, "重启后评分保留");

    let cleared = backend
        .patch(
            &id,
            &Patch {
                rating: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(cleared.rating, 0);
    let disk: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    assert!(disk.get("rating").is_none(), "未评分不落盘");
    assert_eq!(disk["future_field"], serde_json::json!({"floor": 2}));
}

#[test]
fn rating_filter_matches_unrated_and_at_least_thresholds() {
    let server = spawn_server(route_map());
    let (_tmp, backend) = fresh_lib();
    let article_id = capture_article(&backend, &server, "https://example.com/rf", "筛选文章", "作者甲");
    let article = backend.item(&article_id).unwrap();
    let mut ids = Vec::new();
    for filename in ["inline.png", "second.png"] {
        let dest = dest_for(&article, filename);
        let AdoptImageOutcome::Added { id } =
            backend.adopt_article_image(&article_id, &dest).unwrap()
        else {
            panic!("应新增图库条目");
        };
        ids.push(id);
    }
    backend
        .patch(
            &ids[0],
            &Patch {
                rating: Some(5),
                ..Default::default()
            },
        )
        .unwrap();
    backend
        .patch(
            &ids[1],
            &Patch {
                rating: Some(3),
                ..Default::default()
            },
        )
        .unwrap();

    let filter = |rating| Filter {
        scope: Some(ScopeFilter::Gallery),
        rating,
        ..Default::default()
    };
    assert_eq!(query_ids(&backend, filter(Some(RatingFilter::Unrated))).len(), 0);
    let at_least_4 = query_ids(&backend, filter(Some(RatingFilter::AtLeast(4))));
    assert_eq!(at_least_4, vec![ids[0].clone()]);
    let at_least_3 = query_ids(&backend, filter(Some(RatingFilter::AtLeast(3))));
    assert_eq!(at_least_3.len(), 2);
    let at_least_5 = query_ids(&backend, filter(Some(RatingFilter::AtLeast(5))));
    assert_eq!(at_least_5, vec![ids[0].clone()]);
    // 清除评分后重新落入未评分。
    backend
        .patch(
            &ids[0],
            &Patch {
                rating: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
    let unrated = query_ids(&backend, filter(Some(RatingFilter::Unrated)));
    assert_eq!(unrated, vec![ids[0].clone()]);
}

#[test]
fn clip_catalog_lists_ordered_images_and_tracks_adoption_and_multi_source() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let a1 = capture_article(&backend, &server, "https://example.com/a1", "第一篇文章", "作者甲");
    let a2 = capture_article(&backend, &server, "https://example.com/a2", "第二篇文章", "作者乙");
    let article1 = backend.item(&a1).unwrap();
    let article2 = backend.item(&a2).unwrap();
    let dest_inline_1 = dest_for(&article1, "inline.png");
    let dest_second_1 = dest_for(&article1, "second.png");
    let dest_inline_2 = dest_for(&article2, "inline.png");

    let catalog = backend.clip_images().unwrap();
    assert!(catalog.unreadable_articles == 0);
    assert_eq!(catalog.entries.len(), 6, "两篇文章各 3 张正文配图");
    let article1_entries: Vec<_> = catalog
        .entries
        .iter()
        .filter(|e| e.article_id == a1)
        .collect();
    assert_eq!(article1_entries.len(), 3);
    assert_eq!(article1_entries[0].index, 1);
    assert_eq!(article1_entries[0].total, 3);
    let dest_cover_1 = dest_for(&article1, "cover.png");
    assert_eq!(article1_entries[0].dest, dest_cover_1);
    assert_eq!(article1_entries[1].dest, dest_inline_1);
    assert_eq!(article1_entries[2].dest, dest_second_1);
    assert!(article1_entries[1].file_path.as_ref().unwrap().is_file());
    assert!(article1_entries[1].gallery_id.is_none());
    // 目录默认不污染主图库：尚未采纳时图库空间只有剪藏文章。
    let gallery_items = query_ids(
        &backend,
        Filter {
            scope: Some(ScopeFilter::Gallery),
            ..Default::default()
        },
    );
    assert!(gallery_items.is_empty());

    // 从文章一采纳，再从文章二采纳同字节图片：复用既有条目并追加出处。
    let AdoptImageOutcome::Added { id: g1 } =
        backend.adopt_article_image(&a1, &dest_inline_1).unwrap()
    else {
        panic!("应新增图库条目");
    };
    let dup = backend.adopt_article_image(&a2, &dest_inline_2).unwrap();
    assert_eq!(dup, AdoptImageOutcome::AlreadyInGallery { id: g1.clone() });

    let catalog = backend.clip_images().unwrap();
    let e1 = catalog
        .entries
        .iter()
        .find(|e| e.article_id == a1 && e.dest == dest_inline_1)
        .unwrap();
    let e2 = catalog
        .entries
        .iter()
        .find(|e| e.article_id == a2 && e.dest == dest_inline_2)
        .unwrap();
    assert_eq!(e1.gallery_id.as_deref(), Some(g1.as_str()));
    assert_eq!(e2.gallery_id.as_deref(), Some(g1.as_str()));

    let sources = backend.item_sources(&g1).unwrap();
    assert_eq!(sources.len(), 2, "一张图记录两个出处");
    let s1 = sources.iter().find(|s| s.article_id == a1).unwrap();
    let s2 = sources.iter().find(|s| s.article_id == a2).unwrap();
    assert_eq!(s1.index, 2);
    assert_eq!(s1.total, 3);
    assert_eq!(s1.article_title, "第一篇文章");
    assert_eq!(s1.author.as_deref(), Some("作者甲"));
    assert_eq!(s2.article_title, "第二篇文章");
    assert!(s1.file_path.as_ref().unwrap().is_file());
    assert!(s2.file_path.as_ref().unwrap().is_file());

    // 再次采纳同一来源不重复记录出处。
    let again = backend.adopt_article_image(&a1, &dest_inline_1).unwrap();
    assert_eq!(again, AdoptImageOutcome::AlreadyInGallery { id: g1.clone() });
    assert_eq!(backend.item_sources(&g1).unwrap().len(), 2);
    // 出处改了也能按原文标题/作者搜到这张图库图片。
    let hits = query_ids(
        &backend,
        Filter {
            scope: Some(ScopeFilter::Gallery),
            text: "第二篇文章".into(),
            ..Default::default()
        },
    );
    assert_eq!(hits, vec![g1.clone()]);

    // 派生索引删除后重建仍保留评分与出处。
    backend
        .patch(
            &g1,
            &Patch {
                rating: Some(5),
                ..Default::default()
            },
        )
        .unwrap();
    // Windows 不允许删除仍被 SQLite 连接持有的文件，先释放当前后端再重建派生索引。
    drop(backend);
    fs::remove_file(root.join(".fullfold").join("index.db")).unwrap();
    let reopened = Fullfold::open(&root).unwrap();
    assert_eq!(reopened.item(&g1).unwrap().rating, 5);
    assert_eq!(reopened.item_sources(&g1).unwrap().len(), 2);
    assert_eq!(reopened.clip_images().unwrap().entries.len(), 6);
}

#[test]
fn deleting_either_side_keeps_the_other_and_cross_library_refs_are_ignored() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(&backend, &server, "https://example.com/del", "删除隔离", "作者甲");
    let article = backend.item(&article_id).unwrap();
    let dest = dest_for(&article, "inline.png");
    let AdoptImageOutcome::Added { id: gallery_id } =
        backend.adopt_article_image(&article_id, &dest).unwrap()
    else {
        panic!("应新增图库条目");
    };
    let article_dir = dir_of(&root, &article_id);
    let gallery_dir = dir_of(&root, &gallery_id);
    let article_file = article_dir.join(&dest);
    let gallery_file = gallery_dir.join("files").join("original.png");
    assert!(article_file.is_file() && gallery_file.is_file());
    let original_bytes = fs::read(&article_file).unwrap();

    // 删除图库一侧：文章原图仍完好、仍出现在配图目录中（状态回到未入库）。
    backend.trash(&[gallery_id.clone()]).unwrap();
    let after_trash = backend.clip_images().unwrap();
    let entry = after_trash
        .entries
        .iter()
        .find(|e| e.article_id == article_id && e.dest == dest)
        .unwrap();
    assert!(entry.gallery_trashed);
    assert_eq!(fs::read(&article_file).unwrap(), original_bytes, "进回收站的图库条目不影响文章原图");
    backend.purge(&[gallery_id.clone()]).unwrap();
    assert!(article_file.is_file(), "彻底删除图库图片不得删除文章原图");
    assert_eq!(fs::read(&article_file).unwrap(), original_bytes);
    let catalog = backend.clip_images().unwrap();
    let entry = catalog
        .entries
        .iter()
        .find(|e| e.article_id == article_id && e.dest == dest)
        .unwrap();
    assert!(entry.gallery_id.is_none(), "图库侧删除后回到未入库");
    // 可重新从正文加入图库。
    let AdoptImageOutcome::Added { id: re_added } =
        backend.adopt_article_image(&article_id, &dest).unwrap()
    else {
        panic!("重新采纳应成功");
    };
    let gallery_dir = dir_of(&root, &re_added);
    let gallery_file = gallery_dir.join("files").join("original.png");

    // 跨库保护：把整库复制到新位置并改成另一个库 ID，旧出处不再生效。
    let other_root = tmp.path().join("other-library");
    copy_dir(&root, &other_root);
    let lib_json = other_root.join(".fullfold").join("library.json");
    let mut lib_value: serde_json::Value =
        serde_json::from_slice(&fs::read(&lib_json).unwrap()).unwrap();
    lib_value["id"] = serde_json::json!("lib_other");
    fs::write(&lib_json, serde_json::to_vec_pretty(&lib_value).unwrap()).unwrap();
    let other = Fullfold::open(&other_root).unwrap();
    assert!(
        other.item_sources(&re_added).unwrap().is_empty(),
        "复制到其它资料库后出处引用必须失效"
    );
    let other_entry = other
        .clip_images()
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.article_id == article_id && e.dest == dest)
        .unwrap();
    assert!(other_entry.gallery_id.is_none(), "其它资料库不应把旧关联当成已入库");

    // 删除文章一侧：图库原图仍在；回收站文章不再列出配图与出处，彻底删除文章后也一样。
    backend.trash(&[article_id.clone()]).unwrap();
    let after_article_trash = backend.clip_images().unwrap();
    assert!(
        !after_article_trash.entries.iter().any(|e| e.article_id == article_id),
        "回收站文章不列入配图目录"
    );
    assert!(
        backend.item_sources(&re_added).unwrap().is_empty(),
        "回收站文章不再出现在出处列表"
    );
    assert_eq!(fs::read(&gallery_file).unwrap(), original_bytes, "文章进回收站不影响图库原图");
    backend.purge(&[article_id.clone()]).unwrap();
    assert!(gallery_file.is_file(), "彻底删除文章不得删除图库图片原件");
    assert_eq!(fs::read(&gallery_file).unwrap(), original_bytes);
    let gallery = backend.item(&re_added).unwrap();
    assert_eq!(gallery.kind, ItemKind::Image);
    assert!(backend.item_sources(&re_added).unwrap().is_empty());
    let counts = backend.counts().unwrap();
    assert_eq!(counts.trashed, 0);
    assert_eq!(counts.all, 1, "文章彻底删除后图库图片仍有效");
}

#[allow(clippy::too_many_arguments)]
fn write_clip_article(
    root: &Path,
    id: &str,
    added_at: &str,
    source_url: &str,
    title: &str,
    author: &str,
    dest: &str,
    image_bytes: &[u8],
) -> PathBuf {
    let year = &added_at[0..4];
    let month = &added_at[5..7];
    let dir = root
        .join(year)
        .join(format!("{year}-{month}"))
        .join(id);
    let image_path = dir.join(dest);
    fs::create_dir_all(image_path.parent().unwrap()).unwrap();
    fs::write(&image_path, image_bytes).unwrap();
    let markdown = format!("# {title}\n\n![图]({dest})\n");
    fs::write(dir.join("files").join("content.md"), markdown.as_bytes()).unwrap();
    let item = serde_json::json!({
        "schema_version": 1,
        "id": id,
        "title": title,
        "kind": "article",
        "added_at": added_at,
        "original_filename": "content.md",
        "ext": "md",
        "bytes": markdown.len(),
        "width": 4,
        "height": 3,
        "sha256": "articlehash",
        "source_url": source_url,
        "author": author,
        "published_at": "2026-12-17",
        "inline_images": [{"path": dest, "width": 4, "height": 3}],
    });
    fs::write(
        dir.join("item.json"),
        serde_json::to_vec_pretty(&item).unwrap(),
    )
    .unwrap();
    dir
}

fn strip_sources(root: &Path, gallery_id: &str) {
    let path = dir_of(root, gallery_id).join("item.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("sources");
    fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

#[test]
fn legacy_same_url_and_filename_is_unconfirmed_until_real_content_dedup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let article_id = "cap_legacy_same";
    let dest = "files/inline/same.jpg";
    let url = "https://example.com/same-name";
    let bytes_a = png_bytes(4, 3, [10, 120, 220, 255]);
    let bytes_b = png_bytes(4, 3, [220, 30, 30, 255]);
    let article_dir = write_clip_article(
        &root,
        article_id,
        "2026-12-17T00:00:00.000Z",
        url,
        "同名异图",
        "作者甲",
        dest,
        &bytes_a,
    );
    let backend = Fullfold::open(&root).unwrap();

    let AdoptImageOutcome::Added { id: legacy_id } =
        backend.adopt_article_image(&article_id.to_string(), dest).unwrap()
    else {
        panic!("首次采纳应新增图库条目");
    };
    let legacy_dir = dir_of(&root, &legacy_id);

    // 模拟旧版图库条目：只有来源网址与原始文件名，没有持久化出处。
    strip_sources(&root, &legacy_id);
    drop(backend);
    fs::remove_file(root.join(".fullfold").join("index.db")).unwrap();
    let backend = Fullfold::open(&root).unwrap();

    let entry = |backend: &Fullfold| {
        backend
            .clip_images()
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.article_id == article_id && e.dest == dest)
            .unwrap()
    };
    let before = entry(&backend);
    assert_eq!(before.gallery_id, None, "仅元数据吻合不得认定已入库");
    assert!(!before.gallery_trashed);
    assert!(before.gallery_unconfirmed, "旧图无法确认内容时必须标记未确认");

    // 同内容显式加入：复用既有 SHA 去重并补出处，不新增条目。
    let same = backend.adopt_article_image(&article_id.to_string(), dest).unwrap();
    assert_eq!(
        same,
        AdoptImageOutcome::AlreadyInGallery {
            id: legacy_id.clone()
        }
    );
    let after_same = entry(&backend);
    assert_eq!(after_same.gallery_id.as_deref(), Some(legacy_id.as_str()));
    assert!(!after_same.gallery_unconfirmed);
    let sources = backend.item_sources(&legacy_id).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].article_id, article_id);

    // 再次退化成旧条目，并让同 URL 同文件名内容变为另一张图。
    strip_sources(&root, &legacy_id);
    drop(backend);
    fs::remove_file(root.join(".fullfold").join("index.db")).unwrap();
    let backend = Fullfold::open(&root).unwrap();
    assert!(entry(&backend).gallery_unconfirmed);
    // 用替换文件的真实刷新方式（新 inode），不能让硬链接把旧图库原件一并改掉。
    let article_file = article_dir.join(dest);
    fs::remove_file(&article_file).unwrap();
    fs::write(&article_file, &bytes_b).unwrap();
    assert!(entry(&backend).gallery_unconfirmed, "内容变更后旧条目仍只是未确认");

    // 显式加入按新内容 SHA 去重：新增条目并记录出处，绝不覆盖异源旧条目。
    let AdoptImageOutcome::Added { id: new_id } =
        backend.adopt_article_image(&article_id.to_string(), dest).unwrap()
    else {
        panic!("不同内容应新增图库条目：{legacy_id}");
    };
    assert_ne!(new_id, legacy_id);
    let legacy_after = backend.item(&legacy_id).unwrap();
    assert!(legacy_after.sources.is_empty(), "不得把新出处写到异源旧条目");
    assert_eq!(
        fs::read(legacy_dir.join("files").join("original.png")).unwrap(),
        bytes_a,
        "旧条目原图不得被覆盖"
    );
    let new_item = backend.item(&new_id).unwrap();
    assert_eq!(
        new_item.sha256,
        sha2::Sha256::digest(&bytes_b)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let new_sources = backend.item_sources(&new_id).unwrap();
    assert_eq!(new_sources.len(), 1);
    assert_eq!(new_sources[0].article_id, article_id);
    let after_change = entry(&backend);
    assert_eq!(after_change.gallery_id.as_deref(), Some(new_id.as_str()));
    assert!(!after_change.gallery_unconfirmed, "显式采纳后应确认到正确条目");
    assert!(!after_change.gallery_trashed);
}

#[test]
fn gallery_original_with_mismatched_real_bytes_is_not_reused_by_stored_sha() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let article_id = "cap_corrupt_gallery";
    let dest = "files/inline/check.jpg";
    let bytes_a = png_bytes(4, 3, [10, 120, 220, 255]);
    let bytes_b = png_bytes(4, 3, [220, 30, 30, 255]);
    write_clip_article(
        &root,
        article_id,
        "2026-12-17T00:00:00.000Z",
        "https://example.com/corrupt",
        "损坏原件",
        "作者甲",
        dest,
        &bytes_a,
    );
    let backend = Fullfold::open(&root).unwrap();
    let AdoptImageOutcome::Added { id: old_id } =
        backend.adopt_article_image(&article_id.to_string(), dest).unwrap()
    else {
        panic!("首次采纳应新增");
    };
    let old_dir = dir_of(&root, &old_id);
    let old_original = old_dir.join("files").join("original.png");
    // 模拟旧条目磁盘原件被外部换成了另一份内容，但 item.json/索引仍记着旧哈希。
    fs::remove_file(&old_original).unwrap();
    fs::write(&old_original, &bytes_b).unwrap();
    strip_sources(&root, &old_id);
    drop(backend);
    fs::remove_file(root.join(".fullfold").join("index.db")).unwrap();
    let backend = Fullfold::open(&root).unwrap();

    let entry = |backend: &Fullfold| {
        backend
            .clip_images()
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.article_id == article_id && e.dest == dest)
            .unwrap()
    };
    assert!(entry(&backend).gallery_unconfirmed);
    let AdoptImageOutcome::Added { id: new_id } =
        backend.adopt_article_image(&article_id.to_string(), dest).unwrap()
    else {
        panic!("旧候选真实原件哈希不符，不能当成同一张图：{old_id}");
    };
    assert_ne!(new_id, old_id);
    assert!(backend.item(&old_id).unwrap().sources.is_empty());
    assert_eq!(
        fs::read(&old_original).unwrap(),
        bytes_b,
        "不得覆盖旧条目里的异源原件"
    );
    assert_eq!(
        fs::read(dir_of(&root, &new_id).join("files").join("original.png")).unwrap(),
        bytes_a
    );
    let after = entry(&backend);
    assert_eq!(after.gallery_id.as_deref(), Some(new_id.as_str()));
    assert!(!after.gallery_unconfirmed);
}

#[test]
fn clip_pages_are_ordered_and_refresh_after_rename_delete_restore_and_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let bytes_a = png_bytes(4, 3, [10, 120, 220, 255]);
    let bytes_b = png_bytes(4, 3, [220, 30, 30, 255]);
    let old_id = "cap_page_old";
    let new_id = "cap_page_new";
    write_clip_article(
        &root,
        old_id,
        "2026-12-17T00:00:00.000Z",
        "https://example.com/old",
        "旧文章",
        "作者甲",
        "files/inline/old.jpg",
        &bytes_a,
    );
    write_clip_article(
        &root,
        new_id,
        "2026-12-18T00:00:00.000Z",
        "https://example.com/new",
        "新文章",
        "作者乙",
        "files/inline/new.jpg",
        &bytes_b,
    );
    let backend = Fullfold::open(&root).unwrap();

    let first = backend.clip_images_page(0, 1).unwrap();
    assert_eq!(first.total, 2);
    assert_eq!(first.entries.len(), 1);
    assert_eq!(first.entries[0].article_id, new_id);
    assert_eq!(first.next_offset, Some(1));
    assert_eq!(first.pending_articles, 0);
    assert!(first.entries[0].gallery_id.is_none());
    assert!(!first.entries[0].gallery_unconfirmed);
    let second = backend.clip_images_page(1, 1).unwrap();
    assert_eq!(second.entries.len(), 1);
    assert_eq!(second.entries[0].article_id, old_id);
    assert_eq!(second.next_offset, None);

    // 改标题后分页直接反映（元数据来自 items 表，不重读文章文件）。
    backend
        .patch(
            &new_id.to_string(),
            &Patch {
                title: Some("改过的标题".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let renamed = backend.clip_images_page(0, 1).unwrap();
    assert_eq!(renamed.entries[0].article_title, "改过的标题");

    // 删除/回收站：目录立即过滤；恢复后原样出现。
    backend.trash(&[new_id.to_string()]).unwrap();
    let trashed = backend.clip_images_page(0, 10).unwrap();
    assert_eq!(trashed.total, 1);
    assert_eq!(trashed.entries[0].article_id, old_id);
    backend.restore(&[new_id.to_string()]).unwrap();
    let restored = backend.clip_images_page(0, 10).unwrap();
    assert_eq!(restored.total, 2);
    assert_eq!(restored.entries[0].article_id, new_id);
    assert_eq!(restored.entries[0].article_title, "改过的标题");

    // 旧库只靠 item.json / content.md 可重建派生索引与目录。
    drop(backend);
    fs::remove_file(root.join(".fullfold").join("index.db")).unwrap();
    let rebuilt = Fullfold::open(&root).unwrap();
    let page = rebuilt.clip_images_page(0, 10).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.entries[0].article_id, new_id);
    assert_eq!(page.entries[0].article_title, "改过的标题");
    assert_eq!(rebuilt.clip_images().unwrap().entries.len(), 2);
    assert_eq!(
        rebuilt.clip_images_backfill_step(8).unwrap().pending_articles,
        0
    );
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn batch_adopt_reports_per_item_outcomes_and_errors_do_not_abort_others() {
    let server = spawn_server(route_map());
    let (tmp, backend) = fresh_lib();
    let root = tmp.path().join("library");
    let article_id = capture_article(&backend, &server, "https://example.com/batch", "批量采纳", "作者甲");
    let article = backend.item(&article_id).unwrap();
    let inline_dest = dest_for(&article, "inline.png");
    let second_dest = dest_for(&article, "second.png");

    let result = backend
        .adopt_article_images(&[
            (article_id.clone(), inline_dest.clone()),
            (article_id.clone(), "files/inline/missing.png".to_string()),
            (article_id.clone(), second_dest.clone()),
            (article_id.clone(), inline_dest.clone()),
        ])
        .unwrap();
    assert_eq!(result.items.len(), 4);
    let added = result.items[0].outcome.as_ref().unwrap();
    let AdoptImageOutcome::Added { id: first_id } = added.clone() else {
        panic!("第一张应新增");
    };
    assert!(result.items[1].outcome.is_err(), "无效路径作为单项错误回报");
    let AdoptImageOutcome::Added { id: second_id } = result.items[2].outcome.as_ref().unwrap()
    else {
        panic!("第二张应新增");
    };
    assert_ne!(first_id, *second_id);
    assert_eq!(
        result.items[3].outcome.as_ref().unwrap(),
        &AdoptImageOutcome::AlreadyInGallery { id: first_id.clone() },
        "重复项按既有去重回报"
    );
    let catalog = backend.clip_images().unwrap();
    let in_gallery = catalog
        .entries
        .iter()
        .filter(|e| e.article_id == article_id && e.gallery_id.is_some())
        .count();
    assert_eq!(in_gallery, 2);
    let _ = root;
}

#[test]
fn rating_reported_reports_partial_failure_and_reads_back_current_value() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let article_id = "cap_rating_report";
    let dest = "files/inline/report.jpg";
    write_clip_article(
        &root,
        article_id,
        "2026-12-17T00:00:00.000Z",
        "https://example.com/rating-report",
        "评分回读",
        "作者甲",
        dest,
        &png_bytes(4, 3, [10, 120, 220, 255]),
    );
    let backend = Fullfold::open(&root).unwrap();
    let AdoptImageOutcome::Added { id } =
        backend.adopt_article_image(&article_id.to_string(), dest).unwrap()
    else {
        panic!("应新增图库条目");
    };
    let outcomes = backend.set_rating_reported(&[id.clone(), "cap_missing".into()], 4);
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0].id, id);
    assert!(outcomes[0].error.is_none());
    assert_eq!(outcomes[0].item.as_ref().unwrap().rating, 4);
    assert_eq!(outcomes[1].id, "cap_missing");
    assert!(outcomes[1].error.is_some());
    assert!(outcomes[1].item.is_none());

    // 非法值写入失败后回读当前真实评分（仍是 4），不能只回报错误而不给真实值。
    let failed = backend.set_rating_reported(&[id.clone()], 9);
    assert_eq!(failed.len(), 1);
    assert!(failed[0].error.is_some());
    assert_eq!(failed[0].item.as_ref().unwrap().rating, 4);
    assert_eq!(backend.item(&id).unwrap().rating, 4);
}

#[test]
fn copied_library_re_adopt_keeps_per_library_sources_and_rebuild_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let article_id = "cap_copy_source";
    let dest = "files/inline/copy.jpg";
    write_clip_article(
        &root,
        article_id,
        "2026-12-17T00:00:00.000Z",
        "https://example.com/copy-source",
        "复制库出处",
        "作者甲",
        dest,
        &png_bytes(4, 3, [10, 120, 220, 255]),
    );
    let backend = Fullfold::open(&root).unwrap();
    let old_library_id = backend.info().id;
    let AdoptImageOutcome::Added { id } =
        backend.adopt_article_image(&article_id.to_string(), dest).unwrap()
    else {
        panic!("应新增图库条目");
    };
    assert_eq!(backend.item_sources(&id).unwrap().len(), 1);
    drop(backend);

    let other_root = tmp.path().join("other-library");
    copy_dir(&root, &other_root);
    let lib_json = other_root.join(".fullfold").join("library.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&lib_json).unwrap()).unwrap();
    value["id"] = serde_json::json!("lib_other");
    fs::write(&lib_json, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    let other = Fullfold::open(&other_root).unwrap();
    assert!(
        other.item_sources(&id).unwrap().is_empty(),
        "复制库改 ID 后旧库出处不得当作本库出处"
    );
    let entry_in_other = |backend: &Fullfold| {
        backend
            .clip_images()
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.article_id == article_id && e.dest == dest)
            .unwrap()
    };
    assert!(entry_in_other(&other).gallery_id.is_none());
    assert_eq!(
        other
            .article_image_statuses(&article_id.to_string(), &[dest.to_string()])
            .unwrap()[0]
            .state,
        fullfold_core::ArticleImageState::InGalleryUnlinked { id: id.clone() },
        "旧库出处不能算本库出处：同图存在但本库文章尚未记入"
    );
    // 在复制库里用相同 article_id / dest 重新采纳：追加本库来源，但保留旧库来源。
    let again = other.adopt_article_image(&article_id.to_string(), dest).unwrap();
    assert_eq!(again, AdoptImageOutcome::AlreadyInGallery { id: id.clone() });
    assert_eq!(
        other
            .article_image_statuses(&article_id.to_string(), &[dest.to_string()])
            .unwrap()[0]
            .state,
        fullfold_core::ArticleImageState::InGallery { id: id.clone() }
    );
    let item_json = |root: &Path| -> serde_json::Value {
        serde_json::from_slice(&fs::read(dir_of(root, &id).join("item.json")).unwrap()).unwrap()
    };
    let persisted = item_json(&other_root);
    let sources = persisted["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2, "持久化必须同时保留两个库的来源");
    assert!(sources.iter().any(|s| s["library_id"] == old_library_id.as_str()));
    assert!(sources.iter().any(|s| s["library_id"] == "lib_other"));
    let other_sources = other.item_sources(&id).unwrap();
    assert_eq!(other_sources.len(), 1);
    assert_eq!(other_sources[0].article_id, article_id);
    assert_eq!(entry_in_other(&other).gallery_id.as_deref(), Some(id.as_str()));
    drop(other);

    // 删除派生索引重建后结果保持一致：本库仍准确看到自己的来源。
    fs::remove_file(other_root.join(".fullfold").join("index.db")).unwrap();
    let rebuilt = Fullfold::open(&other_root).unwrap();
    let rebuilt_sources = rebuilt.item_sources(&id).unwrap();
    assert_eq!(rebuilt_sources.len(), 1);
    assert_eq!(rebuilt_sources[0].article_id, article_id);
    assert_eq!(entry_in_other(&rebuilt).gallery_id.as_deref(), Some(id.as_str()));
    assert_eq!(item_json(&other_root)["sources"].as_array().unwrap().len(), 2);

    // 原库视角仍只看到原库来源，不把复制库的新来源混入。
    let original = Fullfold::open(&root).unwrap();
    let original_sources = original.item_sources(&id).unwrap();
    assert_eq!(original_sources.len(), 1);
    assert_eq!(original_sources[0].article_id, article_id);
    let original_entry = original
        .clip_images()
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.article_id == article_id && e.dest == dest)
        .unwrap();
    assert_eq!(original_entry.gallery_id.as_deref(), Some(id.as_str()));
}

#[test]
fn copied_library_changed_content_does_not_overwrite_other_library_source() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let article_id = "cap_copy_diff";
    let dest = "files/inline/diff.jpg";
    let bytes_a = png_bytes(4, 3, [20, 140, 220, 255]);
    let bytes_b = png_bytes(4, 3, [220, 60, 30, 255]);
    write_clip_article(
        &root,
        article_id,
        "2026-12-17T00:00:00.000Z",
        "https://example.com/copy-diff",
        "复制库异源",
        "作者甲",
        dest,
        &bytes_a,
    );
    let backend = Fullfold::open(&root).unwrap();
    let old_library_id = backend.info().id;
    let AdoptImageOutcome::Added { id: old_id } =
        backend.adopt_article_image(&article_id.to_string(), dest).unwrap()
    else {
        panic!("应新增图库条目");
    };
    drop(backend);
    let old_original = dir_of(&root, &old_id).join("files").join("original.png");
    assert_eq!(fs::read(&old_original).unwrap(), bytes_a);

    let other_root = tmp.path().join("other-library");
    copy_dir(&root, &other_root);
    let lib_json = other_root.join(".fullfold").join("library.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&lib_json).unwrap()).unwrap();
    value["id"] = serde_json::json!("lib_other");
    fs::write(&lib_json, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    // 复制库中同 article_id/dest 改成另一张图：重新采纳必须新建条目，不能复用或覆盖旧条目。
    let other_article_file = other_root
        .join("2026")
        .join("2026-12")
        .join(article_id)
        .join(dest);
    fs::remove_file(&other_article_file).unwrap();
    fs::write(&other_article_file, &bytes_b).unwrap();

    let other = Fullfold::open(&other_root).unwrap();
    let again = other.adopt_article_image(&article_id.to_string(), dest).unwrap();
    let AdoptImageOutcome::Added { id: new_id } = again else {
        panic!("异源内容必须新增图库条目：{again:?}");
    };
    assert_ne!(new_id, old_id);
    let old_item = other.item(&old_id).unwrap();
    assert_eq!(old_item.sources.len(), 1, "新来源不得写到异源旧条目");
    assert_eq!(old_item.sources[0].library_id, old_library_id);
    assert_eq!(old_item.sha256, sha2::Sha256::digest(&bytes_a)
        .iter().map(|b| format!("{b:02x}")).collect::<String>());
    assert_eq!(
        fs::read(dir_of(&other_root, &old_id).join("files").join("original.png")).unwrap(),
        bytes_a,
        "旧条目原件不得被覆盖"
    );
    let new_sources = other.item_sources(&new_id).unwrap();
    assert_eq!(new_sources.len(), 1);
    assert_eq!(new_sources[0].article_id, article_id);
    assert!(other.item_sources(&old_id).unwrap().is_empty());
    let entry = other
        .clip_images()
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.article_id == article_id && e.dest == dest)
        .unwrap();
    assert_eq!(entry.gallery_id.as_deref(), Some(new_id.as_str()));
    assert!(!entry.gallery_trashed);
    drop(other);

    fs::remove_file(other_root.join(".fullfold").join("index.db")).unwrap();
    let rebuilt = Fullfold::open(&other_root).unwrap();
    let rebuilt_entry = rebuilt
        .clip_images()
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.article_id == article_id && e.dest == dest)
        .unwrap();
    assert_eq!(rebuilt_entry.gallery_id.as_deref(), Some(new_id.as_str()));
    assert_eq!(rebuilt.item_sources(&new_id).unwrap().len(), 1);
    assert!(rebuilt.item_sources(&old_id).unwrap().is_empty());
    assert_eq!(rebuilt.item(&old_id).unwrap().sources.len(), 1);
}

#[test]
fn restore_adopted_image_verifies_original_appends_source_and_recovers_after_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let bytes_a = png_bytes(4, 3, [30, 160, 90, 255]);
    let bytes_b = png_bytes(4, 3, [200, 40, 40, 255]);
    let article_a = "cap_restore_a";
    let dest_a = "files/inline/a.jpg";
    let article_b = "cap_restore_b";
    let dest_b = "files/inline/b.jpg";
    let article_c = "cap_restore_c";
    let dest_c = "files/inline/c.jpg";
    for (id, dest, bytes) in [
        (article_a, dest_a, &bytes_a),
        (article_b, dest_b, &bytes_a),
        (article_c, dest_c, &bytes_b),
    ] {
        write_clip_article(
            &root,
            id,
            "2026-12-17T00:00:00.000Z",
            &format!("https://example.com/{id}"),
            id,
            "作者甲",
            dest,
            bytes,
        );
    }
    let backend = Fullfold::open(&root).unwrap();
    let AdoptImageOutcome::Added { id: gallery_id } =
        backend.adopt_article_image(&article_a.to_string(), dest_a).unwrap()
    else {
        panic!("应新增图库条目");
    };
    backend.trash(&[gallery_id.clone()]).unwrap();
    assert!(backend.item(&gallery_id).unwrap().deleted_at.is_some());
    let status = |article: &str, dest: &str| {
        backend
            .article_image_statuses(&article.to_string(), &[dest.to_string()])
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
            .state
    };
    assert_eq!(
        status(article_b, dest_b),
        fullfold_core::ArticleImageState::InTrash { id: gallery_id.clone() }
    );

    // 异源文章（内容不同）不能恢复、也不能补出处或改动回收站条目。
    let mismatch = backend.restore_adopted_image(
        &article_c.to_string(),
        dest_c,
        &gallery_id,
    );
    assert!(mismatch.is_err());
    assert!(backend.item(&gallery_id).unwrap().deleted_at.is_some());
    assert_eq!(backend.item(&gallery_id).unwrap().sources.len(), 1);
    assert_eq!(backend.item_sources(&gallery_id).unwrap().len(), 1);

    // 同图来源一次恢复并补齐出处；重复调用幂等。
    backend
        .restore_adopted_image(&article_b.to_string(), dest_b, &gallery_id)
        .unwrap();
    assert!(backend.item(&gallery_id).unwrap().deleted_at.is_none());
    assert_eq!(status(article_b, dest_b), fullfold_core::ArticleImageState::InGallery {
        id: gallery_id.clone(),
    });
    let sources = backend.item_sources(&gallery_id).unwrap();
    assert_eq!(sources.len(), 2, "恢复确认后应一次补齐并记录两个同图来源");
    assert!(sources.iter().any(|s| s.article_id == article_a));
    assert!(sources.iter().any(|s| s.article_id == article_b));
    let catalog_entry = backend
        .clip_images()
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.article_id == article_b && e.dest == dest_b)
        .unwrap();
    assert_eq!(catalog_entry.gallery_id.as_deref(), Some(gallery_id.as_str()));
    assert!(!catalog_entry.gallery_trashed);
    assert_eq!(query_ids(&backend, Filter {
        scope: Some(ScopeFilter::Gallery),
        ..Default::default()
    }), vec![gallery_id.clone()]);
    backend
        .restore_adopted_image(&article_b.to_string(), dest_b, &gallery_id)
        .unwrap();
    assert_eq!(backend.item_sources(&gallery_id).unwrap().len(), 2, "幂等不重复写出处");
    assert_eq!(backend.item(&gallery_id).unwrap().sources.len(), 2);

    // 回收站条目磁盘原件被换成异源字节：拒绝恢复且不覆盖原件；修复后可再次恢复。
    backend.trash(&[gallery_id.clone()]).unwrap();
    let gallery_original = dir_of(&root, &gallery_id).join("files").join("original.png");
    assert_eq!(fs::read(&gallery_original).unwrap(), bytes_a);
    fs::remove_file(&gallery_original).unwrap();
    fs::write(&gallery_original, &bytes_b).unwrap();
    let corrupt = backend.restore_adopted_image(&article_b.to_string(), dest_b, &gallery_id);
    assert!(corrupt.is_err());
    assert!(backend.item(&gallery_id).unwrap().deleted_at.is_some());
    assert_eq!(fs::read(&gallery_original).unwrap(), bytes_b);
    assert_eq!(backend.item(&gallery_id).unwrap().sources.len(), 2);
    // 修复原件后重试可恢复（失败不会卡死）。
    fs::remove_file(&gallery_original).unwrap();
    fs::write(&gallery_original, &bytes_a).unwrap();
    backend
        .restore_adopted_image(&article_b.to_string(), dest_b, &gallery_id)
        .unwrap();
    assert!(backend.item(&gallery_id).unwrap().deleted_at.is_none());
    assert_eq!(backend.item(&gallery_id).unwrap().sources.len(), 2);
    let restored_entry = backend
        .clip_images()
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.article_id == article_b && e.dest == dest_b)
        .unwrap();
    assert_eq!(restored_entry.gallery_id.as_deref(), Some(gallery_id.as_str()));
    assert!(!restored_entry.gallery_trashed);
    assert_eq!(status(article_b, dest_b), fullfold_core::ArticleImageState::InGallery {
        id: gallery_id.clone(),
    });
}
