//! 图库评分/出处与媒体标注共存的最小隔离回归（临时库，不联网、不碰真实数据）。

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use fullfold_core::{
    AdoptImageOutcome, Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload,
    CaptureSource, Filter, Fullfold, ImageNote, ImportSource, Patch, RatingFilter, ScopeFilter,
    Sort, VideoNote,
};

fn png_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(16, 12, image::Rgba([30, 180, 30, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

struct TestServer {
    base: String,
}

fn spawn_server(body: Vec<u8>) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let body = Arc::new(body);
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
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) if line == "\r\n" || line == "\n" => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: image/png\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    TestServer {
        base: format!("http://{addr}"),
    }
}

fn capture_article(backend: &Fullfold, server: &TestServer) -> String {
    let inline = format!("{}/inline.png", server.base);
    let markdown = format!("# 共存验证文章\n\n![内联]({inline})\n");
    let html = format!("<html><body><h1>共存验证文章</h1><img src=\"{inline}\"></body></html>");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/coexist".to_string(),
            title: "共存验证文章".to_string(),
            site: "example.com".to_string(),
            author: Some("作者甲".to_string()),
            published_at: Some("2026-12-18".to_string()),
            excerpt: Some("摘要".to_string()),
            private_url: None,
        },
        images: vec![CaptureImage {
            url: inline.clone(),
            alt: "内联".to_string(),
            role: "inline".to_string(),
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown,
            html,
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert!(report.failed.is_empty(), "捕获失败：{:?}", report.failed);
    report.items[0].clone()
}

fn dir_of(root: &Path, id: &str) -> PathBuf {
    fn walk(dir: &Path, id: &str) -> Option<PathBuf> {
        for entry in fs::read_dir(dir).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().and_then(|n| n.to_str()) == Some(".fullfold") {
                    continue;
                }
                if let Some(found) = walk(&path, id) {
                    return Some(found);
                }
            } else if path.file_name().and_then(|n| n.to_str()) == Some("item.json") {
                let text = fs::read_to_string(&path).ok()?;
                let json: serde_json::Value = serde_json::from_str(&text).ok()?;
                if json.get("id").and_then(|v| v.as_str()) == Some(id) {
                    return path.parent().map(Path::to_path_buf);
                }
            }
        }
        None
    }
    walk(root, id).unwrap_or_else(|| panic!("找不到条目目录 {id}"))
}

fn erase_index(root: &Path) {
    let db = root.join(".fullfold").join("index.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(PathBuf::from(format!("{}{suffix}", db.display())));
    }
}

#[test]
fn rating_sources_media_notes_and_unknown_fields_coexist_across_reopen_and_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let server = spawn_server(png_bytes());
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let root = tmp.path().join("library");

    let article_id = capture_article(&backend, &server);
    let article = backend.item(&article_id).unwrap();
    let dest = article
        .inline_images
        .iter()
        .map(|image| image.path.clone())
        .find(|path| path.starts_with("files/inline/"))
        .expect("文章应保存内联配图");
    let AdoptImageOutcome::Added { id } =
        backend.adopt_article_image(&article_id, &dest).unwrap()
    else {
        panic!("应新增图库条目");
    };
    let json_path = dir_of(&root, &id).join("item.json");
    let original_path = backend.original_path(&id).unwrap();
    let original_before = fs::read(&original_path).unwrap();

    // 注入未知字段并重开，模拟其它版本写入的额外元数据。
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    let schema_before = value["schema_version"].clone();
    value["future_field"] = serde_json::json!({"floor": 2});
    value["other_version"] = serde_json::json!(["keep"]);
    fs::write(&json_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    drop(backend);
    let backend = Fullfold::open(&root).unwrap();

    // 依次写入评分、图片标注、视频笔记；每次只改自己的字段。
    let rated = backend
        .patch(
            &id,
            &Patch {
                rating: Some(4),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(rated.rating, 4);
    assert_eq!(rated.sources.len(), 1, "评分补丁不得清掉出处");
    assert!(rated.image_notes.is_empty());

    let with_image = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(vec![ImageNote {
                    id: " ".to_string(),
                    x: 0.2,
                    y: 0.8,
                    text: "  图片标注  ".to_string(),
                    created_at: 10,
                    updated_at: 0,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(with_image.rating, 4, "图片标注补丁不得清掉评分");
    assert_eq!(with_image.sources.len(), 1);
    assert_eq!(with_image.image_notes.len(), 1);
    assert_eq!(with_image.image_notes[0].text, "图片标注");

    let with_video = backend
        .patch(
            &id,
            &Patch {
                video_notes: Some(vec![VideoNote {
                    id: "v1".to_string(),
                    video_id: " ".to_string(),
                    at_ms: 1500,
                    text: "  视频笔记  ".to_string(),
                    created_at: 20,
                    updated_at: 0,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(with_video.rating, 4);
    assert_eq!(with_video.sources.len(), 1, "视频笔记补丁不得清掉出处");
    assert_eq!(with_video.image_notes.len(), 1, "视频笔记补丁不得清掉图片标注");
    assert_eq!(with_video.video_notes.len(), 1);
    assert_eq!(with_video.video_notes[0].video_id, "v0");
    assert_eq!(with_video.video_notes[0].text, "视频笔记");

    let stored: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    assert_eq!(stored["schema_version"], schema_before);
    assert_eq!(stored["rating"], serde_json::json!(4));
    assert!(stored["sources"].as_array().is_some_and(|s| s.len() == 1));
    assert!(stored["image_notes"].as_array().is_some_and(|n| n.len() == 1));
    assert!(stored["video_notes"].as_array().is_some_and(|n| n.len() == 1));
    assert_eq!(stored["future_field"], serde_json::json!({"floor": 2}));
    assert_eq!(stored["other_version"], serde_json::json!(["keep"]));
    assert_eq!(fs::read(&original_path).unwrap(), original_before, "原件字节不变");

    // 删除派生索引重开：评分、出处、两类标注与未知字段均从 item.json 完整恢复。
    drop(backend);
    erase_index(&root);
    let backend = Fullfold::open(&root).unwrap();
    let rebuilt = backend.item(&id).unwrap();
    assert_eq!(rebuilt.rating, 4);
    assert_eq!(rebuilt.sources.len(), 1);
    assert_eq!(rebuilt.image_notes, with_video.image_notes);
    assert_eq!(rebuilt.video_notes, with_video.video_notes);
    assert_eq!(fs::read(&original_path).unwrap(), original_before, "重建索引不改原件");

    // 重建后的索引同时支持评分筛选、标注文字搜索与出处文章的图库搜索。
    for needle in ["图片标注", "视频笔记", "共存验证文章"] {
        let page = backend
            .query(
                &Filter {
                    scope: Some(ScopeFilter::Gallery),
                    text: needle.to_string(),
                    ..Default::default()
                },
                Sort::AddedDesc,
                0,
                20,
            )
            .unwrap();
        assert!(
            page.items.iter().any(|item| item.id == id),
            "索引重建后应命中：{needle}"
        );
    }
    assert_eq!(
        backend.item_sources(&id).unwrap().len(),
        1,
        "重建索引后出处仍可解析"
    );

    // 清除评分只移除 rating，不丢来源、标注与未知字段。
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
    assert_eq!(cleared.sources.len(), 1);
    assert_eq!(cleared.image_notes.len(), 1);
    assert_eq!(cleared.video_notes.len(), 1);
    let disk: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    assert!(disk.get("rating").is_none(), "清除评分不落盘 rating");
    assert_eq!(disk["future_field"], serde_json::json!({"floor": 2}));
    assert_eq!(disk["other_version"], serde_json::json!(["keep"]));
    assert_eq!(fs::read(&original_path).unwrap(), original_before);
    let sources_after: HashMap<_, _> = backend
        .item_sources(&id)
        .unwrap()
        .into_iter()
        .map(|s| (s.article_id, s.dest))
        .collect();
    assert!(sources_after.contains_key(&article_id));
}


fn second_png_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(12, 10, image::Rgba([220, 160, 40, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

#[test]
fn historical_over_limit_media_rating_sources_tags_cross_item_undo_and_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let server = spawn_server(png_bytes());
    let backend = Fullfold::open(&root).unwrap();

    // A：从剪藏正文加入图库，带真实出处；B：本地导入第二张图，供切条目验证。
    let article_id = capture_article(&backend, &server);
    let article = backend.item(&article_id).unwrap();
    let dest = article
        .inline_images
        .iter()
        .map(|image| image.path.clone())
        .find(|path| path.starts_with("files/inline/"))
        .expect("文章应保存内联配图");
    let AdoptImageOutcome::Added { id: id_a } =
        backend.adopt_article_image(&article_id, &dest).unwrap()
    else {
        panic!("应新增图库条目 A");
    };
    let original_a = backend.original_path(&id_a).unwrap();
    let original_a_before = fs::read(&original_a).unwrap();
    let imported = backend
        .import(
            vec![ImportSource::Bytes {
                bytes: second_png_bytes(),
                filename: "second.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert!(imported.failed.is_empty(), "导入 B 失败：{:?}", imported.failed);
    let id_b = imported.imported_ids[0].clone();
    let original_b = backend.original_path(&id_b).unwrap();
    let original_b_before = fs::read(&original_b).unwrap();

    // 模拟旧版本历史数据：A 已有 205 条图片/视频超限笔记（含 900 字文字）、评分、出处和未知字段。
    let json_a = dir_of(&root, &id_a).join("item.json");
    let json_b = dir_of(&root, &id_b).join("item.json");
    let huge = "史".repeat(900);
    let seed_images: Vec<ImageNote> = (0..205)
        .map(|i| ImageNote {
            id: format!("hist{i}"),
            x: 0.5,
            y: 0.5,
            text: if i == 2 {
                huge.clone()
            } else {
                format!("历史图片 {i}")
            },
            created_at: i as i64,
            updated_at: 0,
        })
        .collect();
    let seed_videos: Vec<VideoNote> = (0..205)
        .map(|i| VideoNote {
            id: format!("histv{i}"),
            video_id: "v0".to_string(),
            at_ms: (i as u64 + 1) * 100,
            text: if i == 0 {
                huge.clone()
            } else {
                format!("历史视频 {i}")
            },
            created_at: i as i64,
            updated_at: 0,
        })
        .collect();
    let mut value_a: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_a).unwrap()).unwrap();
    let schema_before = value_a["schema_version"].clone();
    value_a["rating"] = serde_json::json!(4);
    value_a["image_notes"] = serde_json::to_value(&seed_images).unwrap();
    value_a["video_notes"] = serde_json::to_value(&seed_videos).unwrap();
    value_a["future_field"] = serde_json::json!({"floor": 2, "note_history": true});
    value_a["other_version"] = serde_json::json!(["keep"]);
    fs::write(&json_a, serde_json::to_vec_pretty(&value_a).unwrap()).unwrap();
    let mut value_b: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_b).unwrap()).unwrap();
    value_b["other_version"] = serde_json::json!(["b-keep"]);
    fs::write(&json_b, serde_json::to_vec_pretty(&value_b).unwrap()).unwrap();

    // 重开读取：历史超限记录原样返回，不截断、不改写。
    drop(backend);
    let backend = Fullfold::open(&root).unwrap();
    let loaded_a = backend.item(&id_a).unwrap();
    assert_eq!(loaded_a.rating, 4);
    assert_eq!(loaded_a.sources.len(), 1, "加入图库的出处应来自 item.json");
    assert_eq!(loaded_a.image_notes, seed_images);
    assert_eq!(loaded_a.video_notes, seed_videos);

    // 同条目 A 做标签变更：评分、出处、历史超限笔记、未知字段与原件全部保持不变。
    let tagged_a = backend
        .patch(
            &id_a,
            &Patch {
                tags: Some(vec!["联合回归".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(tagged_a.rating, 4);
    assert_eq!(tagged_a.sources.len(), 1);
    assert_eq!(tagged_a.tags, vec!["联合回归".to_string()]);
    assert_eq!(tagged_a.image_notes, seed_images);
    assert_eq!(tagged_a.video_notes, seed_videos);
    let disk_a: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_a).unwrap()).unwrap();
    assert_eq!(disk_a["schema_version"], schema_before);
    assert_eq!(disk_a["rating"], serde_json::json!(4));
    assert!(disk_a["sources"].as_array().is_some_and(|s| s.len() == 1));
    assert_eq!(disk_a["image_notes"].as_array().unwrap().len(), 205);
    assert_eq!(disk_a["video_notes"].as_array().unwrap().len(), 205);
    assert_eq!(disk_a["image_notes"][2]["text"], serde_json::json!(huge));
    assert_eq!(disk_a["future_field"], serde_json::json!({"floor": 2, "note_history": true}));
    assert_eq!(disk_a["other_version"], serde_json::json!(["keep"]));
    assert_eq!(fs::read(&original_a).unwrap(), original_a_before);

    // 切到条目 B 写入评分与视频笔记：A 不受影响，B 保持独立。
    let updated_b = backend
        .patch(
            &id_b,
            &Patch {
                rating: Some(2),
                video_notes: Some(vec![VideoNote {
                    id: "bv1".to_string(),
                    video_id: "v0".to_string(),
                    at_ms: 500,
                    text: "B 视频笔记".to_string(),
                    created_at: 1,
                    updated_at: 0,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated_b.rating, 2);
    assert_eq!(updated_b.video_notes.len(), 1);
    assert!(updated_b.image_notes.is_empty());
    assert_eq!(backend.item(&id_a).unwrap().image_notes, seed_images);

    // 删除 A 的一条历史标注（纯删除清理允许），其余字段不变；B 不变。
    let mut deleted_incoming = seed_images.clone();
    deleted_incoming.remove(2);
    let deleted = backend
        .patch(
            &id_a,
            &Patch {
                image_notes: Some(deleted_incoming.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(deleted.image_notes.len(), 204);
    assert!(!deleted.image_notes.iter().any(|n| n.id == "hist2"));
    assert_eq!(deleted.rating, 4);
    assert_eq!(deleted.sources.len(), 1);
    assert_eq!(deleted.video_notes, seed_videos);
    assert_eq!(backend.item(&id_b).unwrap().rating, 2);
    assert_eq!(backend.item(&id_b).unwrap().video_notes, updated_b.video_notes);

    // 撤销删除：按权威最新列表恢复被删记录（900 字/205 条原样恢复）；B 仍不受影响。
    let mut restored_incoming = deleted_incoming.clone();
    restored_incoming.insert(2, seed_images[2].clone());
    let restored = backend
        .patch(
            &id_a,
            &Patch {
                image_notes: Some(restored_incoming),
                restored_image_note_ids: vec!["hist2".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(restored.image_notes, seed_images);
    assert_eq!(restored.image_notes[2].text.chars().count(), 900);
    assert_eq!(restored.video_notes, seed_videos);
    assert_eq!(restored.rating, 4);
    assert_eq!(restored.sources.len(), 1);
    assert_eq!(backend.item(&id_b).unwrap().video_notes, updated_b.video_notes);

    // 删索引重建后重开：A/B 全部字段、出处、标签与未知字段从真相源完整恢复。
    drop(backend);
    erase_index(&root);
    let rebuilt = Fullfold::open(&root).unwrap();
    let rebuilt_a = rebuilt.item(&id_a).unwrap();
    assert_eq!(rebuilt_a.rating, 4);
    assert_eq!(rebuilt_a.sources.len(), 1);
    assert_eq!(rebuilt_a.tags, vec!["联合回归".to_string()]);
    assert_eq!(rebuilt_a.image_notes, seed_images);
    assert_eq!(rebuilt_a.video_notes, seed_videos);
    let rebuilt_b = rebuilt.item(&id_b).unwrap();
    assert_eq!(rebuilt_b.rating, 2);
    assert_eq!(rebuilt_b.video_notes, updated_b.video_notes);
    assert!(rebuilt_b.image_notes.is_empty());
    let disk_a_after: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_a).unwrap()).unwrap();
    assert_eq!(disk_a_after["future_field"], serde_json::json!({"floor": 2, "note_history": true}));
    assert_eq!(disk_a_after["other_version"], serde_json::json!(["keep"]));
    let disk_b_after: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_b).unwrap()).unwrap();
    assert_eq!(disk_b_after["other_version"], serde_json::json!(["b-keep"]));
    assert_eq!(fs::read(&original_a).unwrap(), original_a_before, "A 原件字节不变");
    assert_eq!(fs::read(&original_b).unwrap(), original_b_before, "B 原件字节不变");
    assert_eq!(rebuilt.item_sources(&id_a).unwrap().len(), 1, "重建后出处仍可解析");
    let by_tag = rebuilt
        .query(
            &Filter {
                scope: Some(ScopeFilter::Gallery),
                text: "联合回归".to_string(),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            20,
        )
        .unwrap();
    assert!(by_tag.items.iter().any(|item| item.id == id_a));
    let by_rating = rebuilt
        .query(
            &Filter {
                scope: Some(ScopeFilter::Gallery),
                rating: Some(RatingFilter::AtLeast(4)),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            20,
        )
        .unwrap();
    assert!(by_rating.items.iter().any(|item| item.id == id_a));
    assert!(!by_rating.items.iter().any(|item| item.id == id_b));
}
