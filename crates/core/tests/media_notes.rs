//! 媒体标注核心持久化回归：隔离临时库，不读取真实图库。
//!
//! 覆盖：旧 `item.json` 缺省兼容、图片/视频标注规范化、省略空字段、
//! 未知字段与其他元数据保留、原件字节不变、索引删毁重建、按标注文字搜索。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold, ImageNote,
    ItemKind, Patch, Sort, VideoNote,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

fn png_bytes() -> Vec<u8> {
    let pixels = [40u8, 120, 200, 255].repeat(64);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 8, 8, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn to_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn capture_image(backend: &Fullfold) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/photo".to_string(),
            title: "示例图片".to_string(),
            site: "example.com".to_string(),
            ..CaptureSource::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/photo.png".to_string(),
            alt: "示例".to_string(),
            data_base64: Some(format!(
                "data:image/png;base64,{}",
                to_base64(&png_bytes())
            )),
            role: "cover".to_string(),
            ..CaptureImage::default()
        }],
        ..CapturePayload::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    report.items[0].clone()
}

fn item_json_path(root: &Path, id: &str) -> PathBuf {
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
                    return Some(path);
                }
            }
        }
        None
    }
    walk(root, id).unwrap_or_else(|| panic!("找不到 {id} 的 item.json"))
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn img(id: &str, x: f32, y: f32, text: &str) -> ImageNote {
    ImageNote {
        id: id.to_string(),
        x,
        y,
        text: text.to_string(),
        created_at: 100,
        updated_at: 0,
    }
}

fn vid(id: &str, video_id: &str, at_ms: u64, text: &str) -> VideoNote {
    VideoNote {
        id: id.to_string(),
        video_id: video_id.to_string(),
        at_ms,
        text: text.to_string(),
        created_at: 200,
        updated_at: 0,
    }
}

#[test]
fn legacy_item_json_gets_defaults_and_patch_preserves_unknown_fields_and_original() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_image(&backend);
    let path = item_json_path(&backend.info().root, &id);

    // 模拟旧版 item.json（缺 media notes 字段）+ 正式评分字段与未知字段并存。
    let mut json = read_json(&path);
    let schema_before = json.get("schema_version").cloned().unwrap();
    json.as_object_mut().unwrap().remove("image_notes");
    json.as_object_mut().unwrap().remove("video_notes");
    json["rating"] = serde_json::json!(5);
    json["provenance"] = serde_json::json!({"source":"example","url":"https://example.com/photo"});
    fs::write(&path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();

    // 重新打开：旧文件缺字段仍可读取。
    let backend = Fullfold::open(backend.info().root).unwrap();
    let item = backend.item(&id).unwrap();
    assert!(item.image_notes.is_empty());
    assert!(item.video_notes.is_empty());
    assert_eq!(item.rating, 5, "rating 已是正式字段，读取时不应落入未知字段");
    assert!(item.sources.is_empty());

    let original = backend.original_path(&id).unwrap();
    let original_before = fs::read(&original).unwrap();
    let item_before = backend.item(&id).unwrap();

    // 只写图片标注：规范化文字/坐标、去空、保留未知字段与原有元数据、不碰原件。
    let updated = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(vec![
                    ImageNote {
                        id: " ".to_string(),
                        x: -3.0,
                        y: 9.0,
                        text: "  第一处  ".to_string(),
                        created_at: 111,
                        updated_at: 0,
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.image_notes.len(), 1);
    assert_eq!(updated.image_notes[0].text, "第一处");
    assert_eq!(updated.image_notes[0].x, 0.01);
    assert_eq!(updated.image_notes[0].y, 0.99);
    assert!(updated.image_notes[0].id.starts_with("mn_"));
    assert!(updated.video_notes.is_empty());

    let stored = read_json(&path);
    assert_eq!(stored["schema_version"], schema_before);
    assert_eq!(stored["rating"], serde_json::json!(5));
    assert_eq!(
        stored["provenance"]["url"],
        serde_json::json!("https://example.com/photo")
    );
    assert_eq!(stored["title"], item_before.title);
    assert_eq!(stored["sha256"], item_before.sha256);
    assert!(stored.get("video_notes").is_none(), "空列表不应落盘");
    assert_eq!(fs::read(&original).unwrap(), original_before, "原件字节不变");

    // 失败请求（不存在的条目）返回错误，不破坏当前数据。
    assert!(
        backend
            .patch(
                &"missing".to_string(),
                &Patch {
                    image_notes: Some(vec![img("a", 0.2, 0.3, "不会写入")]),
                    ..Default::default()
                },
            )
            .is_err()
    );
    // 核心拒绝空白/超限的新输入，且失败时磁盘保持原样。
    for bad_text in ["   ".to_string(), "字".repeat(801)] {
        assert!(
            backend
                .patch(
                    &id,
                    &Patch {
                        image_notes: Some(vec![img("a", 0.2, 0.3, "第一处"), img("bad", 0.5, 0.5, &bad_text)]),
                        ..Default::default()
                    },
                )
                .is_err(),
            "核心必须拒绝违规新输入（空或 801 字）"
        );
        assert_eq!(backend.item(&id).unwrap().image_notes[0].text, "第一处");
    }
    assert_eq!(backend.item(&id).unwrap().image_notes[0].text, "第一处");

    // 写入空列表：字段从磁盘省略，读取仍为空。
    let cleared = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(Vec::new()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(cleared.image_notes.is_empty());
    let stored = read_json(&path);
    assert!(stored.get("image_notes").is_none());
    assert_eq!(stored["rating"], serde_json::json!(5));
}

#[test]
fn video_notes_are_normalized_sorted_and_survive_index_rebuild_and_search() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_image(&backend);
    let path = item_json_path(&backend.info().root, &id);

    let updated = backend
        .patch(
            &id,
            &Patch {
                video_notes: Some(vec![
                    vid("b", " ", 5000, "later"),
                    vid("a", "v0", 100, "第一处笔记"),
                    vid("a", "v0", 400, "重复 ID 需换号"),
                    vid("c", "v1", 50, "另一段视频"),
                ]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.video_notes.len(), 4);
    let v0: Vec<_> = updated
        .video_notes
        .iter()
        .filter(|n| n.video_id == "v0")
        .collect();
    assert_eq!(v0[0].at_ms, 100);
    assert_eq!(v0[0].text, "第一处笔记");
    assert_eq!(v0[1].at_ms, 400);
    assert_eq!(v0[2].at_ms, 5000);
    assert_ne!(v0[0].id, v0[1].id, "重复 ID 必须换成唯一 ID");

    // 保留旧高亮/未知字段：写标注只改标注字段。
    let before = read_json(&path);
    assert!(before["video_notes"].is_array());
    let item_before = backend.item(&id).unwrap();
    assert_eq!(item_before.kind, ItemKind::Image);

    // 删掉派生索引（含 WAL/SHM）后重开应从 item.json 完整重建。
    drop(backend);
    let index = tmp.path().join("lib").join(".fullfold").join("index.db");
    for suffix in ["", "-wal", "-shm"] {
        let target = PathBuf::from(format!("{}{suffix}", index.display()));
        let _ = fs::remove_file(target);
    }
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let rebuilt = backend.item(&id).unwrap();
    assert_eq!(rebuilt.video_notes, updated.video_notes);
    assert_eq!(rebuilt.image_notes, updated.image_notes);

    // 搜索能命中文档中的视频笔记文字与图片标注文字。
    backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(vec![img("p", 0.4, 0.6, "独有图片标注词")]),
                ..Default::default()
            },
        )
        .unwrap();
    for needle in ["第一处笔记", "独有图片标注词"] {
        let page = backend
            .query(
                &Filter {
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
            "搜索应命中标注文字：{needle}"
        );
    }
}


#[test]
fn text_limit_boundaries_accept_799_and_800_but_reject_801_without_truncation() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_image(&backend);
    for len in [799usize, 800usize] {
        let text = "字".repeat(len);
        let updated = backend
            .patch(
                &id,
                &Patch {
                    image_notes: Some(vec![img("n", 0.5, 0.5, &text)]),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(updated.image_notes[0].text.chars().count(), len);
        assert_eq!(backend.item(&id).unwrap().image_notes[0].text, text);
    }
    let before = backend.item(&id).unwrap().image_notes;
    assert!(
        backend
            .patch(
                &id,
                &Patch {
                    image_notes: Some(vec![img("n", 0.5, 0.5, &"字".repeat(801))]),
                    ..Default::default()
                },
            )
            .is_err()
    );
    assert_eq!(backend.item(&id).unwrap().image_notes, before, "拒绝不得截断或覆盖旧值");
}

#[test]
fn count_limits_199_200_201_and_early_video_insert_keep_every_record() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_image(&backend);

    let mut images: Vec<ImageNote> = (0..199)
        .map(|i| img(&format!("i{i}"), 0.5, 0.5, &format!("图片 {i}")))
        .collect();
    let updated = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(images.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.image_notes.len(), 199);
    images.push(img("i199", 0.5, 0.5, "第 200 条"));
    let updated = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(images.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.image_notes.len(), 200);
    images.push(img("i200", 0.5, 0.5, "第 201 条"));
    assert!(
        backend
            .patch(
                &id,
                &Patch {
                    image_notes: Some(images),
                    ..Default::default()
                },
            )
            .is_err(),
        "200 条后新增必须拒绝，不得挤掉旧记录"
    );
    let stored = backend.item(&id).unwrap().image_notes;
    assert_eq!(stored.len(), 200);
    assert!(stored.iter().any(|n| n.id == "i0"));
    assert!(stored.iter().all(|n| n.id != "i200"));

    // 视频：199 条后插入一条早时间点（at_ms=0）应得到 200 条且排序到最前，不丢旧记录。
    let videos: Vec<VideoNote> = (0..199)
        .map(|i| vid(&format!("v{i}"), "v0", (i as u64 + 1) * 1000, &format!("旧 {i}")))
        .collect();
    let updated = backend
        .patch(
            &id,
            &Patch {
                video_notes: Some(videos.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.video_notes.len(), 199);
    let mut with_early = videos.clone();
    with_early.push(vid("early", "v0", 0, "零点新笔记"));
    let updated = backend
        .patch(
            &id,
            &Patch {
                video_notes: Some(with_early.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.video_notes.len(), 200);
    assert_eq!(updated.video_notes[0].id, "early");
    assert_eq!(updated.video_notes[0].at_ms, 0);
    assert!(updated.video_notes.iter().any(|n| n.id == "v198"));
    with_early.push(vid("extra", "v0", 999_000, "第 201 条"));
    assert!(
        backend
            .patch(
                &id,
                &Patch {
                    video_notes: Some(with_early),
                    ..Default::default()
                },
            )
            .is_err()
    );
    assert_eq!(backend.item(&id).unwrap().video_notes.len(), 200);
}

#[test]
fn historical_over_limit_notes_survive_reads_unrelated_patches_and_index_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_image(&backend);
    let path = item_json_path(&backend.info().root, &id);

    let huge_text = "历".repeat(900);
    let mut seed_images: Vec<ImageNote> = (0..205)
        .map(|i| img(&format!("hist{i}"), 0.5, 0.5, &format!("历史图片 {i}")))
        .collect();
    seed_images[0].text = huge_text.clone();
    let mut seed_videos: Vec<VideoNote> = (0..205)
        .map(|i| vid(&format!("hv{i}"), "v0", (i as u64 + 1) * 100, &format!("历史视频 {i}")))
        .collect();
    seed_videos[0].text = huge_text.clone();

    let mut json = read_json(&path);
    json["image_notes"] = serde_json::to_value(&seed_images).unwrap();
    json["video_notes"] = serde_json::to_value(&seed_videos).unwrap();
    json["rating"] = serde_json::json!(4);
    fs::write(&path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();

    // 重开读取（to_item）不得截断文字、不得砍到 200 条、不得改 ID/顺序。
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let read = backend.item(&id).unwrap();
    assert_eq!(read.image_notes, seed_images);
    assert_eq!(read.video_notes, seed_videos);

    // 无关 Patch（标签/收藏/状态）不得改写/丢弃历史标注与未知字段。
    backend
        .patch(
            &id,
            &Patch {
                tags: Some(vec!["清理".into()]),
                favorite: Some(true),
                status: Some(fullfold_core::ItemStatus::Archived),
                ..Default::default()
            },
        )
        .unwrap();
    let after = backend.item(&id).unwrap();
    assert_eq!(after.image_notes, seed_images);
    assert_eq!(after.video_notes, seed_videos);
    let stored = read_json(&path);
    assert_eq!(stored["rating"], serde_json::json!(4));
    assert_eq!(stored["image_notes"][0]["text"], serde_json::json!(huge_text));
    assert_eq!(stored["image_notes"].as_array().unwrap().len(), 205);
    assert_eq!(stored["video_notes"].as_array().unwrap().len(), 205);

    // 历史记录改文字超 800 / 新输入超限均拒绝；纯删除清理与把旧文字改短允许且保留其余全部记录。
    let mut bad = seed_images.clone();
    bad[1].text = "字".repeat(801);
    assert!(
        backend
            .patch(
                &id,
                &Patch {
                    image_notes: Some(bad),
                    ..Default::default()
                },
            )
            .is_err()
    );
    let mut too_many = seed_images.clone();
    too_many.push(img("new", 0.5, 0.5, "新增"));
    assert!(
        backend
            .patch(
                &id,
                &Patch {
                    image_notes: Some(too_many),
                    ..Default::default()
                },
            )
            .is_err()
    );
    let mut cleaned = seed_images.clone();
    cleaned.remove(10);
    cleaned[0].text = "清理后的历史标注".into();
    cleaned[0].updated_at = 123;
    let updated = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(cleaned.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.image_notes, cleaned);
    assert_eq!(updated.video_notes, seed_videos, "图片 Patch 不得碰视频笔记");
    assert_eq!(updated.image_notes.len(), 204);

    // 派生索引删毁重建后仍从 item.json 原样恢复。
    drop(backend);
    let index = tmp.path().join("lib").join(".fullfold").join("index.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", index.display()));
    }
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    assert_eq!(backend.item(&id).unwrap().image_notes, cleaned);
    assert_eq!(backend.item(&id).unwrap().video_notes, seed_videos);
}


#[test]
fn undo_restore_can_reinsert_historical_over_limit_record_without_truncation() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_image(&backend);
    let path = item_json_path(&backend.info().root, &id);
    let huge_text = "史".repeat(900);
    let mut seed: Vec<ImageNote> = (0..205)
        .map(|i| img(&format!("h{i}"), 0.5, 0.5, &format!("历史 {i}")))
        .collect();
    seed[3].text = huge_text.clone();
    let mut json = read_json(&path);
    json["image_notes"] = serde_json::to_value(&seed).unwrap();
    fs::write(&path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let current = backend.item(&id).unwrap();
    assert_eq!(current.image_notes, seed);

    // 普通删除清理允许（不带恢复标记）。
    let after_delete: Vec<ImageNote> = seed
        .iter()
        .filter(|n| n.id != "h3")
        .cloned()
        .collect();
    backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(after_delete),
                ..Default::default()
            },
        )
        .unwrap();

    // 撤销恢复历史超限原记录：原文/超 800/总条数 205 全部保留，不按新输入截断。
    let mut restored = seed
        .iter()
        .filter(|n| n.id != "h3")
        .cloned()
        .collect::<Vec<_>>();
    restored.insert(3, seed[3].clone());
    let updated = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(restored),
                restored_image_note_ids: vec!["h3".into()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.image_notes, seed);
    assert_eq!(updated.image_notes[3].text.chars().count(), 900);
}

#[test]
fn undo_restore_preserves_later_new_records_even_at_count_boundary() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_image(&backend);
    let seed: Vec<ImageNote> = (0..200)
        .map(|i| img(&format!("i{i}"), 0.5, 0.5, &format!("旧 {i}")))
        .collect();
    backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(seed.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let deleted = seed[5].clone();
    let mut after_delete = seed.clone();
    after_delete.remove(5);
    backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(after_delete.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let mut with_new = after_delete.clone();
    with_new.push(img("new_after_delete", 0.4, 0.4, "删除后新增"));
    backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(with_new.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let mut undo = with_new;
    undo.insert(5, deleted.clone());
    let restored = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(undo),
                restored_image_note_ids: vec![deleted.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(restored.image_notes.len(), 201);
    assert_eq!(restored.image_notes[5], deleted);
    assert!(restored.image_notes.iter().any(|n| n.id == "new_after_delete"));
    assert!(restored.image_notes.iter().any(|n| n.id == "i199"));
}
