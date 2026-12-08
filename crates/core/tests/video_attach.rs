//! 「保存整页」时把网页视频附加进文章条目（`attach_video_to_article`）的集成测试。
//!
//! 模拟本地桥：先把上传内容写进库 staging 目录下的临时文件，再交给核心库附加。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, CoreError, Fullfold,
    staging_dir,
};

const PAGE_URL: &str = "https://example.com/post";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

/// 把内容写进 staging 目录下的上传临时文件，返回路径。
fn upload_temp(library: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let dir = staging_dir(library);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn staging_is_empty(root: &Path) -> bool {
    fs::read_dir(staging_dir(root))
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(true)
}

/// 带两个视频占位行的文章：正文、占位 0、正文、占位 1、结尾。
fn article_with_placeholders() -> CapturePayload {
    let markdown = format!(
        "# 带视频的文章\n\n开头段落。\n\n[▶ 视频]({PAGE_URL})\n\n中间段落。\n\n[▶ 视频]({PAGE_URL}#v)\n\n结尾段落。\n"
    );
    let html = format!(
        "<h1>带视频的文章</h1><p>开头段落。</p><p><a href=\"{PAGE_URL}\">▶ 视频</a></p><p>中间段落。</p><p><a href=\"{PAGE_URL}#v\">▶ 视频</a></p><p>结尾段落。</p>"
    );
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: PAGE_URL.to_string(),
            title: "带视频的文章".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown,
            html,
            text: String::new(),
            reading_min: 1,
        }),
        ..Default::default()
    }
}

fn save_article(backend: &Fullfold, payload: &CapturePayload) -> String {
    let report = backend.save_capture(payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    report.items[0].clone()
}

fn read_markdown(backend: &Fullfold, id: &str) -> String {
    let doc = backend.article(&id.to_string()).unwrap();
    fs::read_to_string(doc.markdown_path).unwrap()
}

fn read_snapshot(backend: &Fullfold, id: &str) -> String {
    let doc = backend.article(&id.to_string()).unwrap();
    doc.html_path
        .as_deref()
        .map(|path| fs::read_to_string(path).unwrap())
        .unwrap_or_default()
}

fn article_dir(backend: &Fullfold, id: &str) -> PathBuf {
    let doc = backend.article(&id.to_string()).unwrap();
    doc.markdown_path
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf()
}

fn video_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir.join("files").join("video"))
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

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn attached_video_replaces_placeholder_in_markdown_and_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = save_article(&backend, &article_with_placeholders());
    let sample = fs::read(fixture("sample.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-1.part", &sample);

    let report = backend
        .attach_video_to_article(&id, Some(0), "片头 [花絮].mp4", &temp)
        .unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    assert_eq!(report.items, vec![id.clone()]);
    assert!(!temp.exists(), "临时文件应被移走");
    assert!(staging_is_empty(&library));

    let dir = article_dir(&backend, &id);
    let files = video_files(&dir);
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with(".mp4"));
    assert_eq!(files[0].len(), "12345678.mp4".len());
    let rel = format!("files/video/{}", files[0]);
    assert_eq!(fs::read(dir.join(&rel)).unwrap(), sample);

    let markdown = read_markdown(&backend, &id);
    let expected_line = format!("[▶ 片头 花絮.mp4]({rel})");
    let lines: Vec<&str> = markdown.lines().collect();
    assert_eq!(lines[4], expected_line, "{markdown}");
    assert_eq!(
        lines[8],
        format!("[▶ 视频]({PAGE_URL}#v)"),
        "第二个占位不应被改"
    );

    let snapshot = read_snapshot(&backend, &id);
    assert!(snapshot.contains(&format!("href=\"{rel}\"")), "{snapshot}");
    assert!(snapshot.contains("▶ 片头 花絮.mp4"), "{snapshot}");
    assert_eq!(snapshot.matches("▶ 视频").count(), 1, "{snapshot}");

    // 索引里的正文同步更新，能按视频名搜到文章。
    let mut filter = fullfold_core::Filter::default();
    filter.text = "花絮".to_string();
    let page = backend
        .query(&filter, fullfold_core::Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(page.total, 1);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn slot_numbers_stay_stable_when_attached_out_of_order() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = save_article(&backend, &article_with_placeholders());

    let second = fs::read(fixture("rotated.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-1.part", &second);
    backend
        .attach_video_to_article(&id, Some(1), "second.mp4", &temp)
        .unwrap();
    let first = fs::read(fixture("sample.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-2.part", &first);
    backend
        .attach_video_to_article(&id, Some(0), "first.mp4", &temp)
        .unwrap();

    let markdown = read_markdown(&backend, &id);
    let lines: Vec<&str> = markdown.lines().collect();
    assert!(
        lines[4].starts_with("[▶ first.mp4](files/video/"),
        "{markdown}"
    );
    assert!(
        lines[8].starts_with("[▶ second.mp4](files/video/"),
        "{markdown}"
    );
    assert!(!markdown.contains("▶ 视频"), "{markdown}");

    let snapshot = read_snapshot(&backend, &id);
    let first_at = snapshot.find("▶ first.mp4").expect("snapshot 应含 first");
    let second_at = snapshot.find("▶ second.mp4").expect("snapshot 应含 second");
    assert!(first_at < second_at, "{snapshot}");
    assert!(!snapshot.contains("▶ 视频"), "{snapshot}");
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn missing_slot_appends_video_line_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = save_article(&backend, &article_with_placeholders());
    let sample = fs::read(fixture("sample.mp4")).unwrap();

    let temp = upload_temp(&library, "upload-1.part", &sample);
    backend
        .attach_video_to_article(&id, None, "extra.mp4", &temp)
        .unwrap();
    let markdown = read_markdown(&backend, &id);
    let last = markdown.trim_end().lines().last().unwrap();
    assert!(last.starts_with("[▶ extra.mp4](files/video/"), "{markdown}");
    assert_eq!(markdown.matches("[▶ 视频]").count(), 2, "占位不应被动");
    let snapshot = read_snapshot(&backend, &id);
    assert!(snapshot.trim_end().ends_with("</a></p>"), "{snapshot}");
    assert!(snapshot.contains("▶ extra.mp4"), "{snapshot}");

    // 越界的 slot 同样追加到文末。
    let rotated = fs::read(fixture("rotated.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-2.part", &rotated);
    backend
        .attach_video_to_article(&id, Some(9), "far.mp4", &temp)
        .unwrap();
    let markdown = read_markdown(&backend, &id);
    let last = markdown.trim_end().lines().last().unwrap();
    assert!(last.starts_with("[▶ far.mp4](files/video/"), "{markdown}");
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn attaching_same_video_twice_does_not_rewrite() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = save_article(&backend, &article_with_placeholders());
    let sample = fs::read(fixture("sample.mp4")).unwrap();

    let temp = upload_temp(&library, "upload-1.part", &sample);
    backend
        .attach_video_to_article(&id, Some(0), "clip.mp4", &temp)
        .unwrap();
    let dir = article_dir(&backend, &id);
    let rel = format!("files/video/{}", video_files(&dir)[0]);
    let modified = fs::metadata(dir.join(&rel)).unwrap().modified().unwrap();
    let markdown_before = read_markdown(&backend, &id);

    let temp = upload_temp(&library, "upload-2.part", &sample);
    let report = backend
        .attach_video_to_article(&id, Some(0), "clip.mp4", &temp)
        .unwrap();
    assert_eq!(report.accepted, 0, "{report:?}");
    assert_eq!(report.duplicates, 1, "{report:?}");
    assert!(!temp.exists());
    assert!(staging_is_empty(&library));
    assert_eq!(video_files(&dir).len(), 1);
    assert_eq!(
        fs::metadata(dir.join(&rel)).unwrap().modified().unwrap(),
        modified,
        "已存在的视频文件不应被重写"
    );
    assert_eq!(read_markdown(&backend, &id), markdown_before);
}

#[test]
fn attaching_to_missing_or_non_article_item_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();

    let temp = upload_temp(&library, "upload-1.part", b"whatever");
    let missing = backend.attach_video_to_article(&"cap_nope".to_string(), Some(0), "a.mp4", &temp);
    assert!(
        matches!(missing, Err(CoreError::NotFound(_))),
        "{missing:?}"
    );
    assert!(!temp.exists(), "失败时临时文件也要删掉");

    // 图片条目不是文章，同样当作「文章不存在」。
    let image_dir = tmp.path().join("src");
    fs::create_dir_all(&image_dir).unwrap();
    let image = image_dir.join("a.jpg");
    fs::copy(fixture("exif.jpg"), &image).unwrap();
    let report = backend
        .import(
            vec![fullfold_core::ImportSource::Paths(vec![image])],
            &mut |_| {},
        )
        .unwrap();
    let image_id = report.imported_ids[0].clone();
    let temp = upload_temp(&library, "upload-2.part", b"whatever");
    let not_article = backend.attach_video_to_article(&image_id, Some(0), "a.mp4", &temp);
    assert!(
        matches!(not_article, Err(CoreError::NotFound(_))),
        "{not_article:?}"
    );
    assert!(!temp.exists());
    assert!(staging_is_empty(&library));
}

#[test]
fn non_video_upload_is_rejected_and_article_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = save_article(&backend, &article_with_placeholders());
    let markdown_before = read_markdown(&backend, &id);

    let temp = upload_temp(&library, "upload-1.part", b"<html>not a video</html>");
    let result = backend.attach_video_to_article(&id, Some(0), "fake.mp4", &temp);
    assert!(
        matches!(result, Err(CoreError::Unsupported(_))),
        "{result:?}"
    );
    assert!(!temp.exists());
    assert!(staging_is_empty(&library));
    assert_eq!(read_markdown(&backend, &id), markdown_before);
    assert!(video_files(&article_dir(&backend, &id)).is_empty());
}

/// 回归 PR #1 的致命 Bug：文章本来没有 `snapshot.html`（X / 小红书 / B 站）时，
/// 附加视频只能改 `content.md`，绝不能凭空创建或改写快照。
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn attaching_video_without_snapshot_never_creates_one() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let mut payload = article_with_placeholders();
    // X 等站点按设计不保存快照：html 为空。
    if let Some(article) = payload.article.as_mut() {
        article.html = String::new();
    }
    let id = save_article(&backend, &payload);
    let dir = article_dir(&backend, &id);
    assert!(
        !dir.join("files/snapshot.html").exists(),
        "空 html 不应写快照"
    );

    let sample = fs::read(fixture("sample.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-1.part", &sample);
    let report = backend
        .attach_video_to_article(&id, Some(0), "x.mp4", &temp)
        .unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");

    assert!(
        !dir.join("files/snapshot.html").exists(),
        "附加视频后也绝不能创建 snapshot.html"
    );
    let markdown = read_markdown(&backend, &id);
    assert!(markdown.contains("[▶ x.mp4](files/video/"), "{markdown}");
}
