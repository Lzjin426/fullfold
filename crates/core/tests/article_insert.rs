//! 往已保存文章正文插入内容（`insert_into_article` / `remove_article_insert`）的集成测试。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, CoreError, Filter,
    Fullfold, Highlight, ImportSource, InsertContent, InsertKind, InsertPosition, Item, Patch,
    Sort,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageFormat};

const PAGE_URL: &str = "https://example.com/insert";
const ARTICLE_MD: &str = "# 插入测试\n\n第一段文字。\n\n第二段文字。\n\n结尾段落。\n";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color
        .iter()
        .copied()
        .cycle()
        .take((width * height * 4) as usize)
        .collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

fn bmp(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([10, 200, 30]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Bmp)
        .expect("编码 BMP");
    bytes
}

fn open_library() -> (tempfile::TempDir, Fullfold) {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    (tmp, backend)
}

fn save_article(backend: &Fullfold) -> String {
    let html = "<h1>插入测试</h1><p>第一段文字。</p>";
    save_article_with(backend, PAGE_URL, "插入测试", ARTICLE_MD, html)
}

fn save_article_with(
    backend: &Fullfold,
    url: &str,
    title: &str,
    markdown: &str,
    html: &str,
) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: html.to_string(),
            text: String::new(),
            reading_min: 1,
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    report.items[0].clone()
}

fn import_bytes(backend: &Fullfold, bytes: Vec<u8>, filename: &str) -> String {
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: filename.to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.imported, 1, "{report:?}");
    report.imported_ids[0].clone()
}

fn read_markdown(backend: &Fullfold, id: &str) -> String {
    let doc = backend.article(&id.to_string()).unwrap();
    fs::read_to_string(doc.markdown_path).unwrap()
}

fn read_snapshot(backend: &Fullfold, id: &str) -> String {
    let doc = backend.article(&id.to_string()).unwrap();
    fs::read_to_string(doc.html_path).unwrap()
}

fn article_dir(backend: &Fullfold, id: &str) -> PathBuf {
    let doc = backend.article(&id.to_string()).unwrap();
    doc.markdown_path
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn search(backend: &Fullfold, text: &str) -> Vec<String> {
    let filter = Filter {
        text: text.to_string(),
        ..Default::default()
    };
    backend
        .query(&filter, Sort::AddedDesc, 0, 50)
        .unwrap()
        .items
        .into_iter()
        .map(|summary| summary.id)
        .collect()
}

fn insert(backend: &Fullfold, id: &str, position: InsertPosition, content: InsertContent) -> Item {
    backend
        .insert_into_article(&id.to_string(), position, content)
        .unwrap()
}

#[test]
fn gallery_image_is_copied_inline_and_linked() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let image_id = import_bytes(&backend, png(8, 6, [200, 10, 10, 255]), "red.png");
    let snapshot_before = read_snapshot(&backend, &id);

    let markdown = read_markdown(&backend, &id);
    let after_first = markdown.find("第一段").unwrap() + 3;
    let item = insert(
        &backend,
        &id,
        InsertPosition::After(after_first),
        InsertContent::GalleryItem(image_id),
    );

    let dir = article_dir(&backend, &id);
    let inline = files_in(&dir.join("files").join("inline"));
    assert_eq!(inline.len(), 1, "{inline:?}");
    assert!(inline[0].ends_with(".png"), "{inline:?}");
    let rel = format!("files/inline/{}", inline[0]);
    assert_eq!(
        read_markdown(&backend, &id),
        format!("# 插入测试\n\n第一段文字。\n\n![]({rel})\n\n第二段文字。\n\n结尾段落。\n")
    );
    assert_eq!(item.inserts.len(), 1);
    assert_eq!(item.inserts[0].kind, InsertKind::Image);
    assert_eq!(item.inserts[0].file.as_deref(), Some(rel.as_str()));
    assert_eq!(item.inserts[0].markdown, format!("![]({rel})"));
    assert_eq!(
        read_snapshot(&backend, &id),
        snapshot_before,
        "不改 snapshot.html"
    );
    // 重新读取也能拿到插入记录。
    let reread = backend.item(&id).unwrap();
    assert_eq!(reread.inserts, item.inserts);
}

#[cfg(target_os = "macos")]
#[test]
fn gallery_video_is_copied_and_linked_with_title() {
    let (tmp, backend) = open_library();
    let id = save_article(&backend);
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    let video = src.join("我的 [片段].mp4");
    fs::copy(fixture("sample.mp4"), &video).unwrap();
    let report = backend
        .import(vec![ImportSource::Paths(vec![video])], &mut |_| {})
        .unwrap();
    let video_id = report.imported_ids[0].clone();
    let title = backend.item(&video_id).unwrap().title;

    let item = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::GalleryItem(video_id),
    );

    let dir = article_dir(&backend, &id);
    let videos = files_in(&dir.join("files").join("video"));
    assert_eq!(videos.len(), 1, "{videos:?}");
    assert!(videos[0].ends_with(".mp4"), "{videos:?}");
    let rel = format!("files/video/{}", videos[0]);
    let expected_name = title.replace(['[', ']'], "");
    let expected_name = expected_name.split_whitespace().collect::<Vec<_>>().join(" ");
    let link = format!("[▶ {expected_name}]({rel})");
    assert_eq!(read_markdown(&backend, &id), format!("{ARTICLE_MD}\n{link}\n"));
    assert_eq!(item.inserts[0].kind, InsertKind::Video);
    assert_eq!(item.inserts[0].file.as_deref(), Some(rel.as_str()));
    assert_eq!(
        fs::read(dir.join(&rel)).unwrap(),
        fs::read(fixture("sample.mp4")).unwrap()
    );
}

#[test]
fn inserted_text_is_searchable_and_removal_restores_body() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    assert!(search(&backend, "zebracornflake").is_empty());

    let markdown = read_markdown(&backend, &id);
    let item = insert(
        &backend,
        &id,
        InsertPosition::Before(markdown.find("结尾").unwrap()),
        InsertContent::Text("**zebracornflake** 是插入的文字\n".to_string()),
    );
    assert_eq!(
        read_markdown(&backend, &id),
        "# 插入测试\n\n第一段文字。\n\n第二段文字。\n\n**zebracornflake** 是插入的文字\n\n结尾段落。\n"
    );
    assert_eq!(item.inserts[0].kind, InsertKind::Text);
    assert_eq!(item.inserts[0].file, None);
    assert_eq!(search(&backend, "zebracornflake"), vec![id.clone()]);

    let item = backend
        .remove_article_insert(&id, &item.inserts[0].id)
        .unwrap();
    assert!(item.inserts.is_empty());
    assert_eq!(read_markdown(&backend, &id), ARTICLE_MD);
    assert!(search(&backend, "zebracornflake").is_empty());
}

#[test]
fn highlights_shift_with_insert_and_restore_on_remove() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let markdown = read_markdown(&backend, &id);
    let first = markdown.find("第一段").unwrap();
    let second = markdown.find("第二段").unwrap();
    let highlights = vec![
        Highlight {
            id: "hl_a".to_string(),
            start: first,
            end: first + "第一段".len(),
            quote: "第一段".to_string(),
            color: "yellow".to_string(),
            note: String::new(),
            created_at: 1,
        },
        Highlight {
            id: "hl_b".to_string(),
            start: second,
            end: second + "第二段".len(),
            quote: "第二段".to_string(),
            color: "green".to_string(),
            note: String::new(),
            created_at: 2,
        },
    ];
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(highlights.clone()),
                ..Default::default()
            },
        )
        .unwrap();

    let item = insert(
        &backend,
        &id,
        InsertPosition::Before(second),
        InsertContent::Text("新段落".to_string()),
    );
    let new_markdown = read_markdown(&backend, &id);
    assert_eq!(item.highlights[0], highlights[0], "插入点之前的高亮不动");
    let moved = &item.highlights[1];
    assert_eq!(&new_markdown[moved.start..moved.end], "第二段");

    let item = backend
        .remove_article_insert(&id, &item.inserts[0].id)
        .unwrap();
    assert_eq!(item.highlights, highlights);
    assert_eq!(read_markdown(&backend, &id), ARTICLE_MD);
}

#[test]
fn same_asset_twice_is_stored_once_and_file_lives_until_last_reference() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let image_id = import_bytes(&backend, png(5, 5, [1, 2, 3, 255]), "dup.png");

    let markdown = read_markdown(&backend, &id);
    let first = insert(
        &backend,
        &id,
        InsertPosition::Before(markdown.find("第一段").unwrap()),
        InsertContent::GalleryItem(image_id.clone()),
    );
    let item = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::GalleryItem(image_id),
    );
    assert_eq!(item.inserts.len(), 2);
    let dir = article_dir(&backend, &id);
    let inline_dir = dir.join("files").join("inline");
    let inline = files_in(&inline_dir);
    assert_eq!(inline.len(), 1, "同一素材只存一份：{inline:?}");
    let rel = first.inserts[0].file.clone().unwrap();
    assert_eq!(read_markdown(&backend, &id).matches(&rel).count(), 2);

    // 删掉文末那一处：文件仍被开头那处引用。
    let last_id = item.inserts[1].id.clone();
    let item = backend.remove_article_insert(&id, &last_id).unwrap();
    assert_eq!(item.inserts.len(), 1);
    assert!(dir.join(&rel).is_file(), "仍被引用时不删文件");
    assert_eq!(
        read_markdown(&backend, &id),
        format!("# 插入测试\n\n![]({rel})\n\n第一段文字。\n\n第二段文字。\n\n结尾段落。\n")
    );

    let item = backend
        .remove_article_insert(&id, &item.inserts[0].id)
        .unwrap();
    assert!(item.inserts.is_empty());
    assert!(!dir.join(&rel).exists(), "最后一处引用删掉后删除文件");
    assert_eq!(read_markdown(&backend, &id), ARTICLE_MD);
}

#[test]
fn preexisting_inline_file_is_never_deleted_by_insert_removal() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let bytes = png(7, 7, [9, 99, 199, 255]);
    let image_id = import_bytes(&backend, bytes.clone(), "shared.png");
    let sha = backend.item(&image_id).unwrap().sha256;

    // 模拟剪藏时已落盘、只被 snapshot.html 引用的原有图片（content.md 里没有）。
    let dir = article_dir(&backend, &id);
    let rel = format!("files/inline/{}.png", &sha[..8]);
    fs::create_dir_all(dir.join("files").join("inline")).unwrap();
    fs::write(dir.join(&rel), &bytes).unwrap();
    let snapshot_path = dir.join("files").join("snapshot.html");
    let snapshot = format!("{}<img src=\"{rel}\">", read_snapshot(&backend, &id));
    fs::write(&snapshot_path, &snapshot).unwrap();

    let item = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::GalleryItem(image_id),
    );
    assert_eq!(item.inserts[0].file.as_deref(), Some(rel.as_str()));
    assert!(!item.inserts[0].owned, "复用原有文件，不归插入所有");

    backend
        .remove_article_insert(&id, &item.inserts[0].id)
        .unwrap();
    assert_eq!(read_markdown(&backend, &id), ARTICLE_MD);
    assert_eq!(fs::read(dir.join(&rel)).unwrap(), bytes, "原有素材不能被删");
    assert_eq!(fs::read_to_string(&snapshot_path).unwrap(), snapshot);
}

#[test]
fn removing_owner_first_hands_file_to_remaining_insert() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let image_id = import_bytes(&backend, png(6, 4, [40, 50, 60, 255]), "own.png");

    let first = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::GalleryItem(image_id.clone()),
    );
    let both = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::GalleryItem(image_id),
    );
    assert!(both.inserts[0].owned, "第一次插入新建了文件");
    assert!(!both.inserts[1].owned, "第二次复用同一文件");
    let rel = first.inserts[0].file.clone().unwrap();
    let dir = article_dir(&backend, &id);

    // 先删拥有者：文件仍被第二处引用，所有权转交给它。
    let item = backend
        .remove_article_insert(&id, &both.inserts[0].id)
        .unwrap();
    assert_eq!(item.inserts.len(), 1);
    assert!(item.inserts[0].owned, "所有权转交给剩下的那条");
    assert!(dir.join(&rel).is_file());

    // 再删最后一处：文件已无引用，被回收。
    let item = backend
        .remove_article_insert(&id, &item.inserts[0].id)
        .unwrap();
    assert!(item.inserts.is_empty());
    assert!(!dir.join(&rel).exists(), "最后一条拥有者删掉后回收文件");
    assert_eq!(read_markdown(&backend, &id), ARTICLE_MD);
}

#[test]
fn clipboard_image_bytes_are_saved_as_png() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let item = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::ImageBytes(bmp(4, 3)),
    );
    let rel = item.inserts[0].file.clone().unwrap();
    assert!(rel.starts_with("files/inline/") && rel.ends_with(".png"), "{rel}");
    let bytes = fs::read(article_dir(&backend, &id).join(&rel)).unwrap();
    assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Png);
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (4, 3));
}

#[test]
fn missing_or_non_article_target_is_not_found() {
    let (_tmp, backend) = open_library();
    let image_id = import_bytes(&backend, png(4, 4, [9, 9, 9, 255]), "a.png");

    let missing = backend.insert_into_article(
        &"cap_nope".to_string(),
        InsertPosition::End,
        InsertContent::Text("x".to_string()),
    );
    assert!(matches!(missing, Err(CoreError::NotFound(_))), "{missing:?}");

    let not_article = backend.insert_into_article(
        &image_id,
        InsertPosition::End,
        InsertContent::Text("x".to_string()),
    );
    assert!(
        matches!(not_article, Err(CoreError::NotFound(_))),
        "{not_article:?}"
    );

    let remove_missing = backend.remove_article_insert(&"cap_nope".to_string(), "ins_x");
    assert!(
        matches!(remove_missing, Err(CoreError::NotFound(_))),
        "{remove_missing:?}"
    );
}

#[test]
fn unsupported_asset_is_rejected_and_body_untouched() {
    let (tmp, backend) = open_library();
    let id = save_article(&backend);
    // 第二篇文章：URL 不同才不会被去重。
    let other_article = save_article_with(
        &backend,
        "https://example.com/other",
        "另一篇",
        "另一篇正文\n",
        "",
    );
    let broken_image = import_bytes(&backend, png(4, 4, [5, 5, 5, 255]), "broken.png");
    // 把图库原件换成无法解码的字节，模拟阅读器与解码器都不认识的格式。
    let originals: Vec<PathBuf> = walk_files(&tmp.path().join("lib"))
        .into_iter()
        .filter(|path| path.file_name().is_some_and(|name| name == "original.png"))
        .collect();
    assert_eq!(originals.len(), 1, "{originals:?}");
    fs::write(&originals[0], b"definitely not an image").unwrap();

    let cases = [
        InsertContent::GalleryItem(other_article),
        InsertContent::GalleryItem(broken_image),
        InsertContent::ImageBytes(b"garbage".to_vec()),
        InsertContent::Text("  \n\t\n".to_string()),
    ];
    for content in cases {
        let result = backend.insert_into_article(&id, InsertPosition::End, content.clone());
        assert!(
            matches!(result, Err(CoreError::Unsupported(_))),
            "{content:?} → {result:?}"
        );
    }
    assert_eq!(read_markdown(&backend, &id), ARTICLE_MD);
    assert!(backend.item(&id).unwrap().inserts.is_empty());
    let dir = article_dir(&backend, &id);
    assert!(files_in(&dir.join("files").join("inline")).is_empty());
}

#[test]
fn removing_insert_whose_block_is_gone_only_drops_record() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let item = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::Text("会被外部删掉".to_string()),
    );
    let markdown_path = backend.article(&id).unwrap().markdown_path;
    fs::write(&markdown_path, "外部改写过的正文\n").unwrap();

    let item = backend
        .remove_article_insert(&id, &item.inserts[0].id)
        .unwrap();
    assert!(item.inserts.is_empty());
    assert_eq!(read_markdown(&backend, &id), "外部改写过的正文\n");

    let missing = backend.remove_article_insert(&id, "ins_nope");
    assert!(matches!(missing, Err(CoreError::NotFound(_))), "{missing:?}");
}

#[test]
fn legacy_item_json_without_inserts_still_reads() {
    let (tmp, backend) = open_library();
    let id = save_article(&backend);
    let dir = article_dir(&backend, &id);
    let json_path = dir.join("item.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("inserts");
    fs::write(&json_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    drop(backend);

    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let item = backend.item(&id).unwrap();
    assert!(item.inserts.is_empty());
    let item = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::Text("旧数据也能插".to_string()),
    );
    assert_eq!(item.inserts.len(), 1);
}

#[test]
fn quiet_export_lists_inserted_image_as_asset() {
    let (_tmp, backend) = open_library();
    let id = save_article(&backend);
    let item = insert(
        &backend,
        &id,
        InsertPosition::End,
        InsertContent::ImageBytes(png(3, 3, [0, 0, 255, 255])),
    );
    let rel = item.inserts[0].file.clone().unwrap();
    let file_name = Path::new(&rel).file_name().unwrap().to_owned();

    let quiet = backend.export_quiet(&id).unwrap();
    assert!(
        quiet.assets.iter().any(|path| path.file_name() == Some(&file_name)),
        "{:?}",
        quiet.assets
    );
    assert!(quiet.xml.contains("<img src=\".assets/"), "{}", quiet.xml);

    let markdown_export = backend.export_quiet_markdown(&id, false).unwrap();
    assert!(
        markdown_export
            .assets
            .iter()
            .any(|path| path.file_name() == Some(&file_name)),
        "{:?}",
        markdown_export.assets
    );
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in fs::read_dir(&current).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}
