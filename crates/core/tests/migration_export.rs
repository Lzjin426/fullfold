//! 批量导入（多层目录 / Eagle 全量迁入）与整库无锁定导出的核心验收回归。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::eagle_library::EagleLibrary;
use fullfold_core::folder_import::{
    EagleImportOptions, FolderImportOptions, MigrationPhase,
};
use fullfold_core::library_export::LibraryExportOptions;
use fullfold_core::sync_manifest::{self, PathClass};
use fullfold_core::{
    Backend, CoreError, Filter, Fullfold, ImageNote, ImportSource, ItemKind, Patch, ScopeFilter,
    Sort,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

fn tiny_png(color: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(12, 8, image::Rgba([color[0], color[1], color[2], 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn tiny_svg(color: &str) -> Vec<u8> {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24"><rect width="32" height="24" fill="{color}"/></svg>"#
    )
    .into_bytes()
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, (Vec<u8>, u64)> {
    let mut out = BTreeMap::new();
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (Vec<u8>, u64)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                out.insert(rel, (fs::read(&path).unwrap(), mtime));
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn folder_names(backend: &Fullfold, ids: &[String]) -> Vec<String> {
    let folders = backend.folders().unwrap();
    fn chain(folders: &[fullfold_core::Folder], id: &str) -> Vec<String> {
        let mut parts = Vec::new();
        let mut current = Some(id.to_string());
        let mut guard = 0;
        while let Some(id) = current {
            let Some(folder) = folders.iter().find(|f| f.id == id) else {
                break;
            };
            parts.push(folder.name.clone());
            current = folder.parent.clone();
            guard += 1;
            if guard > 32 {
                break;
            }
        }
        parts.reverse();
        parts
    }
    ids.iter().map(|id| chain(&folders, id).join("/")).collect()
}

fn find_item_by_title(backend: &Fullfold, title: &str) -> fullfold_core::Item {
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    let all: Vec<String> = page.items.iter().map(|i| i.title.clone()).collect();
    let id = page
        .items
        .into_iter()
        .find(|item| item.title == title)
        .unwrap_or_else(|| panic!("未找到标题为 {title} 的条目，现有：{all:?}"))
        .id;
    backend.item(&id).unwrap()
}

#[test]
fn folder_import_restores_tree_skips_duplicates_reports_issues_and_keeps_originals() {
    let source = tempdir().unwrap();
    let src = source.path();
    let red = tiny_png([220, 40, 40]);
    let blue = tiny_png([40, 80, 220]);
    let svg = tiny_svg("#22aa66");
    write_file(&src.join("a/b/c/photo1.png"), &red);
    write_file(&src.join("a/photo2.png"), &blue);
    write_file(&src.join("b/dup.png"), &red);
    write_file(&src.join("a/b/c/broken.png"), b"not an image at all");
    write_file(&src.join("a/notes.txt"), b"unsupported");
    write_file(&src.join("a/b/c/pic.svg"), &svg);
    write_file(&src.join(".DS_Store"), b"junk");
    write_file(&src.join(".hidden/secret.png"), &tiny_png([1, 2, 3]));
    let before = snapshot_tree(src);

    let lib_dir = tempdir().unwrap();
    let backend = Fullfold::open(lib_dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let scan = backend
        .scan_folder_import(src, &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(scan.media_files, 5, "photo1/photo2/dup/broken/svg");
    assert_eq!(scan.estimated_duplicates, 1, "批内重复图应计入预估");
    assert!(scan.issues.iter().any(|issue| issue.name.ends_with("notes.txt")));
    assert!(scan.issues.iter().any(|issue| issue.name.ends_with("notes.txt") && issue.reason.contains("不支持")));
    assert!(!scan.issues.iter().any(|issue| issue.name.contains(".DS_Store")));
    assert!(!scan.issues.iter().any(|issue| issue.name.contains(".hidden")));
    assert_eq!(scan.insufficient_space, false);

    let options = FolderImportOptions::new(src);
    let mut phases = Vec::new();
    let report = backend
        .import_folder_tree(&options, &cancel, &mut |p| phases.push(p))
        .unwrap();
    assert!(!report.canceled);
    assert_eq!(report.imported, 3, "photo1 + photo2 + pic.svg");
    assert_eq!(report.skipped_duplicates, 1);
    assert_eq!(report.failed, 1, "损坏的 broken.png");
    assert_eq!(report.skipped_unsupported, 1, "notes.txt");
    assert!(report.issues.iter().any(|i| i.name.ends_with("broken.png") && i.reason.contains("损坏")));
    assert!(report.issues.iter().any(|i| i.name.ends_with("notes.txt")));
    assert_eq!(report.folders_created, 3, "a / b / c");
    assert!(!phases.is_empty());
    assert!(phases.iter().any(|p| p.phase == MigrationPhase::Copying));

    // 层级 100% 还原，同名文件夹幂等复用（再次导入不应新建文件夹）。
    let folders = backend.folders().unwrap();
    assert_eq!(folders.len(), 3);
    let a = folders.iter().find(|f| f.name == "a").unwrap();
    let b = folders.iter().find(|f| f.name == "b").unwrap();
    let c = folders.iter().find(|f| f.name == "c").unwrap();
    assert!(a.parent.is_none());
    assert_eq!(b.parent.as_deref(), Some(a.id.as_str()));
    assert_eq!(c.parent.as_deref(), Some(b.id.as_str()));

    let photo1 = find_item_by_title(&backend, "photo1");
    assert_eq!(folder_names(&backend, &photo1.folders), vec!["a/b/c"]);
    let photo2 = find_item_by_title(&backend, "photo2");
    assert_eq!(folder_names(&backend, &photo2.folders), vec!["a"]);
    let svg_item = find_item_by_title(&backend, "pic");
    assert_eq!(folder_names(&backend, &svg_item.folders), vec!["a/b/c"]);
    assert_eq!(svg_item.ext, "svg");
    assert!(svg_item.render.is_some());
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    assert_eq!(page.total, 3);
    assert!(page.items.iter().all(|item| item.kind == ItemKind::Image));

    // 新写入条目带 rev=1 与 UTC updated_at（touch 入口）。
    let item_json_path = backend
        .original_path(&photo1.id)
        .unwrap()
        .ancestors()
        .nth(2)
        .unwrap()
        .join("item.json");
    let saved: Value = serde_json::from_slice(&fs::read(&item_json_path).unwrap()).unwrap();
    assert_eq!(saved["rev"], 1);
    assert!(saved["updated_at"].as_str().unwrap().ends_with('Z'));

    // 再导入一次：全部命中重复、不新建文件夹。
    let again = backend
        .import_folder_tree(&options, &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(again.imported, 0);
    assert_eq!(again.skipped_duplicates, 4, "photo1/photo2/dup/svg");
    assert_eq!(again.failed, 1);
    assert_eq!(again.skipped_unsupported, 1);
    assert_eq!(again.folders_created, 0, "同名文件夹必须幂等复用");
    assert_eq!(backend.folders().unwrap().len(), 3);

    // 原目录只读零改动（字节与 mtime 均不变）。
    assert_eq!(snapshot_tree(src), before);
}

#[test]
fn folder_import_cancel_keeps_completed_items_and_reports_canceled() {
    let source = tempdir().unwrap();
    write_file(&source.path().join("x/1.png"), &tiny_png([10, 10, 10]));
    write_file(&source.path().join("x/2.png"), &tiny_png([20, 20, 20]));
    write_file(&source.path().join("x/3.png"), &tiny_png([30, 30, 30]));
    let lib_dir = tempdir().unwrap();
    let backend = Fullfold::open(lib_dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let report = backend
        .import_folder_tree(&FolderImportOptions::new(source.path()), &cancel, &mut |p| {
            if p.imported >= 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
    assert!(report.canceled);
    assert_eq!(report.imported, 1, "已导入的条目保留，不整批回滚");
    assert!(report.imported + report.skipped_duplicates + report.failed + report.skipped_unsupported < 3);
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    assert_eq!(page.total, 1);
    // 没有残留 staging。
    let staging = fullfold_core::meta_dir(lib_dir.path()).join("staging");
    let leftovers: Vec<_> = fs::read_dir(&staging)
        .map(|dir| dir.flatten().collect())
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "取消后不得留下暂存目录");
}

#[test]
fn folder_import_streams_large_video_and_hashes_content() {
    let source = tempdir().unwrap();
    let payload: Vec<u8> = (0..(4 * 1024 * 1024 + 333))
        .map(|i| ((i * 31 + 7) % 251) as u8)
        .collect();
    write_file(&source.path().join("clip/big.mp4"), &payload);
    let lib_dir = tempdir().unwrap();
    let backend = Fullfold::open(lib_dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let report = backend
        .import_folder_tree(&FolderImportOptions::new(source.path()), &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 1);
    let item = find_item_by_title(&backend, "big");
    assert_eq!(item.kind, ItemKind::Video);
    assert_eq!(item.bytes, payload.len() as u64);
    assert_eq!(item.sha256, format!("{:x}", Sha256::digest(&payload)));
    assert_eq!(item.video_file.as_deref(), Some("files/original.mp4"));
}

fn write_eagle_item(root: &Path, id: &str, metadata: &Value, files: &[(&str, &[u8])]) {
    let dir = root.join("images").join(format!("{id}.info"));
    fs::create_dir_all(&dir).unwrap();
    write_file(&dir.join("metadata.json"), &serde_json::to_vec_pretty(metadata).unwrap());
    for (name, bytes) in files {
        write_file(&dir.join(name), bytes);
    }
}

#[test]
fn eagle_migration_preserves_metadata_skips_trash_and_keeps_library_readonly() {
    let eagle_base = tempdir().unwrap();
    let eagle_root = eagle_base.path().join("Sample.library");
    fs::create_dir_all(eagle_root.join("images")).unwrap();
    write_file(
        &eagle_root.join("metadata.json"),
        &serde_json::to_vec_pretty(&json!({
            "applicationVersion": "4.0.0",
            "folders": [
                {
                    "id": "F_TRAVEL",
                    "name": "旅行",
                    "children": [
                        { "id": "F_JAPAN", "name": "日本", "children": [] }
                    ],
                    "password": ""
                },
                { "id": "F_WORK", "name": "工作", "children": [], "password": "" }
            ]
        }))
        .unwrap(),
    );
    let red = tiny_png([230, 50, 50]);
    let blue = tiny_png([50, 90, 230]);
    let green = tiny_png([50, 200, 90]);
    let deleted = tiny_png([200, 200, 50]);
    write_eagle_item(
        &eagle_root,
        "ID_DUP",
        &json!({
            "id": "ID_DUP", "name": "重复图", "ext": "png", "width": 12, "height": 8,
            "tags": ["重复"], "folders": ["F_WORK"]
        }),
        &[("重复图.png", &red)],
    );
    write_eagle_item(
        &eagle_root,
        "ID_A",
        &json!({
            "id": "ID_A", "name": "海边日落", "ext": "png", "width": 12, "height": 8,
            "tags": ["旅行", "风景"], "folders": ["F_JAPAN"], "annotation": "备注内容",
            "url": "https://example.com/a", "star": 4, "isDeleted": false
        }),
        &[("海边日落.png", &red), ("海边日落_thumbnail.png", &red)],
    );
    write_eagle_item(
        &eagle_root,
        "ID_B",
        &json!({
            "id": "ID_B", "name": "设计稿", "ext": "png", "width": 12, "height": 8,
            "tags": ["设计"], "folders": ["F_WORK"], "annotation": "", "star": 2
        }),
        &[("设计稿.png", &blue)],
    );
    write_eagle_item(
        &eagle_root,
        "ID_C",
        &json!({
            "id": "ID_C", "name": "未归类", "ext": "png", "width": 12, "height": 8,
            "tags": [], "folders": [], "star": 0
        }),
        &[("未归类.png", &green)],
    );
    write_eagle_item(
        &eagle_root,
        "ID_TRASH",
        &json!({
            "id": "ID_TRASH", "name": "已删除", "ext": "png", "width": 12, "height": 8,
            "tags": ["回收站"], "folders": ["F_WORK"], "isDeleted": true
        }),
        &[("已删除.png", &deleted)],
    );
    let before = snapshot_tree(&eagle_root);

    let lib_dir = tempdir().unwrap();
    let backend = Fullfold::open(lib_dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let scan = backend
        .scan_eagle_import(&eagle_root, &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(scan.library_name, "Sample");
    assert_eq!(scan.media_files, 4, "A/B/C/DUP 可见，回收站不可见");
    assert_eq!(scan.estimated_duplicates, 1);
    assert_eq!(scan.skipped_deleted, 1);
    assert!(!scan.insufficient_space);

    let options = EagleImportOptions::new(&eagle_root);
    let report = backend
        .import_eagle_library(&options, &cancel, &mut |_| {})
        .unwrap();
    assert!(!report.canceled);
    assert_eq!(report.imported, 3);
    assert_eq!(report.skipped_duplicates, 1);
    assert_eq!(report.skipped_deleted, 1);
    assert_eq!(report.failed, 0);
    assert_eq!(report.folders_created, 4, "Sample 根 + 旅行/日本 + 工作");

    let sea = find_item_by_title(&backend, "海边日落");
    assert_eq!(sea.tags, vec!["旅行", "风景"]);
    assert_eq!(sea.note, "备注内容");
    assert_eq!(sea.source_url.as_deref(), Some("https://example.com/a"));
    assert_eq!(sea.rating, 4);
    assert_eq!(folder_names(&backend, &sea.folders), vec!["Sample/旅行/日本"]);

    let design = find_item_by_title(&backend, "设计稿");
    assert_eq!(design.tags, vec!["设计"]);
    assert_eq!(design.rating, 2);
    assert_eq!(folder_names(&backend, &design.folders), vec!["Sample/工作"]);

    let uncategorized = find_item_by_title(&backend, "未归类");
    assert_eq!(folder_names(&backend, &uncategorized.folders), vec!["Sample"]);

    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    assert_eq!(page.total, 3);
    assert!(page.items.iter().all(|item| item.title != "已删除"));

    // 原 Eagle 库只读零改动。
    assert_eq!(snapshot_tree(&eagle_root), before);
    // 再次打开 Eagle 库仍可正常解析（未被写入任何临时/索引文件）。
    let _ = EagleLibrary::open(&eagle_root).unwrap().load_catalog().unwrap();
    assert_eq!(snapshot_tree(&eagle_root), before);
}

fn write_article_fixture(root: &Path, id: &str, folder: Option<&str>) {
    let dir = root
        .join("2026")
        .join("2026-12")
        .join(id);
    fs::create_dir_all(dir.join("files/inline")).unwrap();
    let inline = tiny_png([90, 150, 210]);
    write_file(&dir.join("files/inline/abcd1234.png"), &inline);
    write_file(&dir.join("files/cover.png"), &inline);
    write_file(
        &dir.join("files/content.md"),
        b"# \xe6\xad\xa3\xe6\x96\x87\xe6\xa0\x87\xe9\xa2\x98\n\n\xe6\xad\xa3\xe6\x96\x87\xe7\xac\xac\xe4\xb8\x80\xe6\xae\xb5\xe3\x80\x82\n\n![\xe5\x86\x85\xe9\x93\xbe\xe5\x9b\xbe](files/inline/abcd1234.png)\n",
    );
    let item = json!({
        "schema_version": 1,
        "id": id,
        "title": "长文剪藏：:非法/字符?",
        "note": "文章备注",
        "tags": ["剪藏", "测试"],
        "folders": folder.map(|f| json!([f])).unwrap_or_else(|| json!([])),
        "kind": "article",
        "status": "filed",
        "added_at": "2026-12-21T08:00:00.000Z",
        "original_filename": "article.md",
        "ext": "md",
        "bytes": 128,
        "width": 12,
        "height": 8,
        "sha256": format!("{:x}", Sha256::digest(b"article-content")),
        "source_url": "https://example.com/article",
        "cover": "files/cover.png",
        "inline_images": [{"path": "files/inline/abcd1234.png", "width": 12, "height": 8}],
        "highlights": [{
            "id": "hl_1", "start": 0, "end": 4, "quote": "正文标题", "color": "yellow",
            "note": "高亮批注"
        }],
        "rating": 3,
        "read": true
    });
    write_file(&dir.join("item.json"), &serde_json::to_vec_pretty(&item).unwrap());
}

#[test]
fn library_export_manifest_checksums_markdown_privacy_and_zip() {
    let src = tempdir().unwrap();
    let red = tiny_png([200, 30, 30]);
    let blue = tiny_png([30, 200, 30]);
    let p1 = src.path().join("输入/红.png");
    let p2 = src.path().join("输入/蓝.png");
    write_file(&p1, &red);
    write_file(&p2, &blue);

    let lib_dir = tempdir().unwrap();
    let backend = Fullfold::open(lib_dir.path()).unwrap();
    let folder_a = backend.create_folder("旅行", None).unwrap();
    let folder_b = backend
        .create_folder_in("2026", Some(&folder_a.id), ScopeFilter::Gallery)
        .unwrap();
    let report_red = backend
        .import(vec![ImportSource::Paths(vec![p1.clone()])], &mut |_| {})
        .unwrap();
    assert_eq!(report_red.imported, 1);
    let img_red = report_red.imported_ids[0].clone();
    let report_blue = backend
        .import(vec![ImportSource::Paths(vec![p2.clone()])], &mut |_| {})
        .unwrap();
    assert_eq!(report_blue.imported, 1);
    let img_blue = report_blue.imported_ids[0].clone();
    backend
        .patch(
            &img_red,
            &Patch {
                title: Some("红色素材".into()),
                note: Some("图片备注".into()),
                add_tags: vec!["旅行".into(), "红色".into()],
                add_folders: vec![folder_b.id.clone()],
                rating: Some(5),
                image_notes: Some(vec![ImageNote {
                    id: "mn_1".into(),
                    x: 0.25,
                    y: 0.5,
                    text: "这里有个细节".into(),
                    created_at: 1,
                    updated_at: 0,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    backend
        .patch(
            &img_blue,
            &Patch {
                title: Some("蓝色素材".into()),
                add_folders: vec![folder_a.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    // patch 走 touch：rev 从 1 增到 2。
    let item_json = backend
        .original_path(&img_red)
        .unwrap()
        .ancestors()
        .nth(2)
        .unwrap()
        .join("item.json");
    let saved: Value = serde_json::from_slice(&fs::read(&item_json).unwrap()).unwrap();
    assert_eq!(saved["rev"], 2);
    assert!(saved["updated_at"].as_str().unwrap().ends_with('Z'));

    // 手工写入一篇带高亮、正文内联图的文章条目（重开库让索引重建收录）。
    let article_id = "cap_01jzzzzzzzzzzzzzzzzzzzzzz";
    write_article_fixture(lib_dir.path(), article_id, Some(&folder_a.id));
    drop(backend);
    let backend = Fullfold::open(lib_dir.path()).unwrap();

    // 放入诱饵密钥与缓存，导出包绝不能包含。
    write_file(
        &fullfold_core::meta_dir(lib_dir.path()).join("bridge.json"),
        br#"{"token":"super-secret-bridge-token"}"#,
    );
    write_file(
        &fullfold_core::meta_dir(lib_dir.path()).join("cache/thumbs/v2-x-1-256.jpg"),
        b"thumb",
    );
    let lib_snapshot = snapshot_tree(lib_dir.path());

    let export_base = tempdir().unwrap();
    let dest = export_base.path().join("导出包");
    let cancel = AtomicBool::new(false);
    let scan = backend.scan_library_export(&dest, true).unwrap();
    assert_eq!(scan.items, 3);
    assert!(!scan.insufficient_space);
    assert!(scan.total_files >= 6);

    let options = LibraryExportOptions::default();
    let report = backend
        .export_library(&dest, &options, &cancel, &mut |_| {})
        .unwrap();
    assert!(!report.canceled);
    assert_eq!(report.output_dir, dest);
    assert_eq!(report.items, 3);
    assert_eq!(report.markdown_files, 3);
    assert!(report.checksums_written);
    assert!(report.zip_path.is_none());

    // 1) 目录结构与隐私红线：绝无 .fullfold / bridge.json / token / 绝对 source_path。
    let output = &report.output_dir;
    assert!(output.join("manifest.json").is_file());
    assert!(output.join("checksums.sha256").is_file());
    assert!(output.join("README.md").is_file());
    assert!(output.join("library").is_dir());
    assert!(output.join("markdown").is_dir());
    let exported = snapshot_tree(output);
    assert!(
        !exported.keys().any(|path| {
            path.contains(".fullfold")
                || path.contains(".tuxia")
                || path.ends_with("bridge.json")
                || path.contains("index.db")
                || path.contains("/cache/")
        }),
        "导出包泄漏了私有或派生文件：{:?}",
        exported.keys().filter(|p| p.contains("bridge") || p.contains(".fullfold")).collect::<Vec<_>>()
    );
    let all_bytes = fs::read(output.join("manifest.json")).unwrap();
    let manifest_text = String::from_utf8_lossy(&all_bytes);
    assert!(!manifest_text.contains("super-secret-bridge-token"));
    let lib_root_str = lib_dir.path().to_string_lossy().replace('\\', "/");
    for (rel, (bytes, _)) in &exported {
        let text = String::from_utf8_lossy(bytes);
        assert!(
            !text.contains("super-secret-bridge-token"),
            "{rel} 泄漏了 bridge token"
        );
        if rel.ends_with("item.json") {
            let value: Value = serde_json::from_slice(bytes).unwrap();
            assert!(
                value.get("source_path").is_none() || value["source_path"].is_null(),
                "{rel} 应默认剔除本机绝对 source_path"
            );
            assert!(
                !String::from_utf8_lossy(bytes).contains(&lib_root_str),
                "{rel} 仍包含本机图库绝对路径"
            );
            assert!(value.get("quiet_doc").is_none() || value["quiet_doc"].is_null());
        }
    }

    // 2) manifest.json：schema / export_complete / 全量条目映射 / 无 gallery·clips 硬编码分区。
    let manifest: Value = serde_json::from_slice(&all_bytes).unwrap();
    assert_eq!(manifest["schema"], "fullfold-export/1");
    assert_eq!(manifest["export_complete"], true);
    assert_eq!(manifest["library"]["name"], backend.info().name);
    assert_eq!(manifest["items"].as_array().unwrap().len(), 3);
    assert!(manifest.get("gallery").is_none());
    assert!(manifest.get("clips").is_none());
    assert!(manifest["tags"].as_array().unwrap().iter().any(|t| t == "旅行"));
    assert!(manifest["folders"].as_array().unwrap().iter().any(|f| f["name"] == "旅行"));
    let article_entry = manifest["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == article_id)
        .unwrap();
    assert_eq!(article_entry["highlights"][0]["quote"], "正文标题");
    assert!(article_entry["markdown_path"].as_str().unwrap().ends_with(".md"));
    let image_entry = manifest["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == img_red)
        .unwrap();
    assert_eq!(image_entry["note"], "图片备注");
    assert_eq!(image_entry["rating"], 5);
    assert_eq!(image_entry["image_notes"][0]["text"], "这里有个细节");

    // 3) checksums.sha256 100% 匹配。
    let checksums = fs::read_to_string(output.join("checksums.sha256")).unwrap();
    let verified = sync_manifest::verify_checksums(output, &checksums).unwrap();
    assert!(verified.is_ok(), "校验和应 100% 匹配：{verified:?}");
    assert_eq!(verified.checked + 1, exported.len(), "除自身外全部文件均须被校验清单覆盖");
    // 导出包文件分类：全部属于 Truth，无 Secret/派生缓存。
    let entries = sync_manifest::scan_tree(output).unwrap();
    assert!(entries.iter().all(|entry| entry.class == PathClass::Truth));

    // 4) Markdown 可读层：保留正文/备注/高亮/标注，相对路径图片全部可读。
    let md_files: Vec<&String> = exported.keys().filter(|p| p.starts_with("markdown/") && p.ends_with(".md")).collect();
    assert_eq!(md_files.len(), 3);
    let mut saw_article_body = false;
    let mut saw_image_note = false;
    for md_rel in &md_files {
        let content = fs::read_to_string(output.join(md_rel)).unwrap();
        if content.contains("图片备注") || content.contains("这里有个细节") {
            saw_image_note = true;
        }
        if content.contains("高亮批注") {
            saw_article_body = true;
            assert!(content.contains("正文第一段"));
            assert!(content.contains("正文标题"));
            assert!(content.contains("文章备注"));
        }
        let md_dir = Path::new(md_rel).parent().unwrap();
        for link in markdown_links(&content) {
            assert!(
                !link.starts_with("http://") && !link.starts_with("https://"),
                "本地链接不应是外链：{link}"
            );
            let target = md_dir.join(&link);
            assert!(
                output.join(&target).is_file(),
                "{md_rel} 中的相对链接不可读：{link} -> {}",
                target.display()
            );
        }
    }
    assert!(saw_article_body, "文章 Markdown 应保留正文、高亮与批注");
    assert!(saw_image_note, "图片 Markdown 应保留备注与图片标注");
    // 文件名清洗：非法字符与 Windows 保留名被处理。
    assert!(md_files.iter().all(|p| !p.contains(':') && !p.contains('?')));

    // 5) 导出过程只读：源图库字节保持不变。
    assert_eq!(snapshot_tree(lib_dir.path()), lib_snapshot);

    // 6) 可选 ZIP + 取消行为（非空目标自动新建子目录）。
    let options_zip = LibraryExportOptions {
        zip: true,
        ..LibraryExportOptions::default()
    };
    let report_zip = backend
        .export_library(&dest, &options_zip, &cancel, &mut |_| {})
        .unwrap();
    assert_ne!(report_zip.output_dir, dest, "非空目标应落到唯一子目录");
    assert!(report_zip.output_dir.starts_with(&dest));
    let zip_path = report_zip.zip_path.clone().unwrap();
    let zip_bytes = fs::read(&zip_path).unwrap();
    assert_eq!(&zip_bytes[..4], b"PK\x03\x04");
    let zip_checksums = fs::read_to_string(report_zip.output_dir.join("checksums.sha256")).unwrap();
    assert!(sync_manifest::verify_checksums(&report_zip.output_dir, &zip_checksums)
        .unwrap()
        .is_ok());

    // 7) 取消导出：返回 canceled 且不留下半成品目录/临时目录。
    let cancel_base = tempdir().unwrap();
    let cancel_dest = cancel_base.path().join("取消导出");
    let cancel_flag = AtomicBool::new(false);
    let canceled = backend
        .export_library(&cancel_dest, &options, &cancel_flag, &mut |p| {
            if p.phase == MigrationPhase::Copying {
                cancel_flag.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
    assert!(canceled.canceled);
    assert!(!cancel_dest.exists(), "取消后目标目录不得出现");
    let leftovers: Vec<_> = fs::read_dir(cancel_base.path())
        .unwrap()
        .flatten()
        .collect();
    assert!(leftovers.is_empty(), "取消后不得残留临时目录：{leftovers:?}");
}

/// 极简 Markdown 本地链接抽取：收集 `](...)` 内非锚点目标。
fn markdown_links(markdown: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = markdown;
    while let Some(pos) = rest.find("](") {
        let after = &rest[pos + 2..];
        let Some(end) = after.find(')') else { break };
        let target = after[..end].trim().trim_start_matches('<').trim_end_matches('>');
        if !target.is_empty() && !target.starts_with('#') {
            links.push(target.replace("%20", " ").replace("%28", "(").replace("%29", ")"));
        }
        rest = &after[end + 1..];
    }
    links
}

#[test]
fn export_options_can_disable_markdown_and_redaction() {
    let src = tempdir().unwrap();
    let file = src.path().join("a.png");
    write_file(&file, &tiny_png([1, 2, 3]));
    let lib = tempdir().unwrap();
    let backend = Fullfold::open(lib.path()).unwrap();
    let imported = backend
        .import(vec![ImportSource::Paths(vec![file.clone()])], &mut |_| {})
        .unwrap();
    let id = imported.imported_ids[0].clone();
    let dest = tempdir().unwrap();
    let options = LibraryExportOptions {
        markdown: false,
        redact_local_paths: false,
        zip: false,
    };
    let report = backend
        .export_library(&dest.path().join("out"), &options, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert_eq!(report.markdown_files, 0);
    assert!(!report.output_dir.join("markdown").exists());
    let manifest: Value =
        serde_json::from_slice(&fs::read(report.output_dir.join("manifest.json")).unwrap()).unwrap();
    let entry = manifest["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap();
    let item_json = report.output_dir.join(entry["item_json"].as_str().unwrap());
    let value: Value = serde_json::from_slice(&fs::read(&item_json).unwrap()).unwrap();
    assert_eq!(
        value["source_path"].as_str(),
        Some(file.display().to_string().as_str())
    );
}

#[test]
fn export_scan_and_unsupported_backend_error_paths_are_safe() {
    let lib = tempdir().unwrap();
    let backend = Fullfold::open(lib.path()).unwrap();
    let dest = tempdir().unwrap().path().join("out");
    let scan = backend.scan_library_export(&dest, true).unwrap();
    assert_eq!(scan.items, 0);
    assert!(!scan.insufficient_space);
    // 目标是普通文件时明确拒绝而不写爆。
    let base = tempdir().unwrap();
    let file = base.path().join("plain.txt");
    fs::write(&file, b"x").unwrap();
    let error = backend
        .export_library(&file, &LibraryExportOptions::default(), &AtomicBool::new(false), &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, CoreError::Unsupported(_)));
    let cancel = AtomicBool::new(false);
    let missing = base.path().join("missing-folder");
    assert!(backend.scan_folder_import(&missing, &cancel, &mut |_| {}).is_err());
}

#[test]
fn folder_import_skip_duplicates_false_merges_into_new_folder_without_deadlock() {
    let source = tempdir().unwrap();
    let red = tiny_png([200, 30, 30]);
    write_file(&source.path().join("a/first.png"), &red);
    write_file(&source.path().join("b/dup.png"), &red);
    let lib = tempdir().unwrap();
    let backend = Fullfold::open(lib.path()).unwrap();
    let mut options = FolderImportOptions::new(source.path());
    options.skip_duplicates = false;
    let cancel = AtomicBool::new(false);
    let report = backend
        .import_folder_tree(&options, &cancel, &mut |_| {})
        .unwrap();
    assert!(!report.canceled);
    assert_eq!(report.imported, 1);
    assert_eq!(report.skipped_duplicates, 1);
    assert_eq!(report.folders_created, 2, "a 与 b 都应创建");
    let item = find_item_by_title(&backend, "first");
    let mut names = folder_names(&backend, &item.folders);
    names.sort();
    assert_eq!(names, vec!["a", "b"], "重复项仍应合并新目录关联");
}

#[test]
fn available_disk_space_handles_relative_missing_path() {
    let probe = Path::new("__fullfold_missing_relative_export_target__");
    assert!(!probe.exists());
    let free = fullfold_core::folder_import::available_disk_space(probe);
    assert!(free.is_some(), "相对且尚不存在的目标应向上找到当前工作目录所在卷");
}

#[test]
fn export_skips_malicious_item_id_without_writing_outside_temp_dir() {
    let src = tempdir().unwrap();
    let file = src.path().join("a.png");
    write_file(&file, &tiny_png([5, 6, 7]));
    let lib = tempdir().unwrap();
    let backend = Fullfold::open(lib.path()).unwrap();
    let imported = backend
        .import(vec![ImportSource::Paths(vec![file])], &mut |_| {})
        .unwrap();
    let id = imported.imported_ids[0].clone();
    let item_path = backend.original_path(&id).unwrap();
    let item_dir = item_path.ancestors().nth(2).unwrap().to_path_buf();
    let malicious_dir = lib.path().join("cap_bad");
    fs::rename(&item_dir, &malicious_dir).unwrap();
    let json_path = malicious_dir.join("item.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    value["id"] = json!("../../../../escape");
    fs::write(&json_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    let dest_base = tempdir().unwrap();
    let dest = dest_base.path().join("a/b/out");
    let scan = backend.scan_library_export(&dest, true).unwrap();
    assert_eq!(scan.items, 0, "非法 ID 条目必须跳过");
    assert!(
        scan.issues
            .iter()
            .any(|issue| issue.reason.contains("ID 非法")),
        "应记录跳过告警：{:?}",
        scan.issues
    );
    let report = backend
        .export_library(
            &dest,
            &LibraryExportOptions::default(),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.items, 0);
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.reason.contains("ID 非法"))
    );
    assert!(!dest_base.path().join("a/b/escape").exists(), "不得穿越写出临时目录");
    let mut found = Vec::new();
    for entry in walkdir::WalkDir::new(dest_base.path()) {
        let entry = entry.unwrap();
        if entry.file_name().to_string_lossy().contains("escape") {
            found.push(entry.path().to_path_buf());
        }
    }
    assert!(found.is_empty(), "任何层级都不得出现穿越目标：{found:?}");
}
