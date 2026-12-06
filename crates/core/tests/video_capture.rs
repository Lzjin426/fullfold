//! 浏览器扩展上传网页视频（`save_captured_video`）的集成测试。
//!
//! 模拟本地桥：先把上传内容写进库 staging 目录下的临时文件，再交给核心库落库。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureVideoMeta, CoreError, Filter, Fullfold, ItemStatus, Sort, staging_dir,
};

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

fn meta(title: &str) -> CaptureVideoMeta {
    CaptureVideoMeta {
        page_url: "https://www.zhihu.com/question/1/answer/2".to_string(),
        page_title: title.to_string(),
        video_url: "https://vdn3.vzuu.com/HD/abc-123.mp4?auth_key=xyz&expiration=1".to_string(),
        content_type: "video/mp4".to_string(),
        tags: vec!["视频".to_string(), " 视频 ".to_string()],
        folders: vec!["not-a-folder".to_string()],
        note: "  备注  ".to_string(),
        ..Default::default()
    }
}

#[cfg(target_os = "macos")]
#[test]
fn captured_video_is_saved_to_inbox() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let folder = backend.create_folder("收藏视频", None).unwrap();
    let sample = fs::read(fixture("sample.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-1.part", &sample);

    let mut meta = meta("一段知乎视频");
    meta.folders.push(folder.id.clone());
    let report = backend.save_captured_video(&meta, &temp).unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    assert_eq!(report.duplicates, 0);
    assert!(report.failed.is_empty());
    assert_eq!(report.items.len(), 1);
    assert!(!temp.exists(), "临时文件应被移入条目目录");
    assert!(staging_is_empty(&library));

    let item = backend.item(&report.items[0]).unwrap();
    assert_eq!(item.kind, fullfold_core::ItemKind::Video);
    assert_eq!(item.status, ItemStatus::Inbox);
    assert!(item.duration_ms > 0);
    assert_eq!((item.width, item.height), (64, 36));
    assert_eq!(item.title, "一段知乎视频");
    assert_eq!(
        item.source_url.as_deref(),
        Some("https://www.zhihu.com/question/1/answer/2")
    );
    assert_eq!(item.tags, vec!["视频".to_string()]);
    assert_eq!(item.folders, vec![folder.id.clone()]);
    assert_eq!(item.note, "备注");

    let original = backend.original_path(&item.id).unwrap();
    assert_eq!(original.file_name().unwrap(), "original.mp4");
    assert_eq!(fs::read(&original).unwrap(), sample);
    assert!(original.with_file_name("poster.jpg").is_file());
    assert!(backend.thumbnail(&item.id, 256).unwrap().is_file());
}

#[cfg(target_os = "macos")]
#[test]
fn captured_video_twice_is_duplicate() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let sample = fs::read(fixture("sample.mp4")).unwrap();

    let first = upload_temp(&library, "upload-1.part", &sample);
    let report = backend.save_captured_video(&meta("视频"), &first).unwrap();
    assert_eq!(report.accepted, 1);

    let second = upload_temp(&library, "upload-2.part", &sample);
    let report = backend.save_captured_video(&meta("视频"), &second).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(report.duplicates, 1);
    assert!(report.items.is_empty());
    assert!(!second.exists(), "重复时应删除临时文件");
    assert!(staging_is_empty(&library));
    assert_eq!(backend.counts().unwrap().all, 1);
}

#[cfg(target_os = "macos")]
#[test]
fn captured_video_title_falls_back_to_video_filename_and_ext_follows_mime() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let sample = fs::read(fixture("sample.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-1.part", &sample);

    let mut meta = meta("   ");
    meta.content_type = "video/quicktime".to_string();
    let report = backend.save_captured_video(&meta, &temp).unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    let item = backend.item(&report.items[0]).unwrap();
    assert_eq!(item.title, "abc-123");
    let original = backend.original_path(&item.id).unwrap();
    assert_eq!(original.file_name().unwrap(), "original.mov");
}

#[cfg(target_os = "macos")]
#[test]
fn captured_video_ext_from_url_when_mime_is_generic() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let sample = fs::read(fixture("sample.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-1.part", &sample);

    let mut meta = meta("t");
    meta.content_type = "application/octet-stream".to_string();
    meta.video_url = "https://cdn.example.com/a/clip.M4V?sig=1".to_string();
    let report = backend.save_captured_video(&meta, &temp).unwrap();
    let original = backend.original_path(&report.items[0]).unwrap();
    assert_eq!(original.file_name().unwrap(), "original.m4v");
}

#[test]
fn captured_html_is_rejected_and_cleaned_up() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let temp = upload_temp(
        &library,
        "upload-1.part",
        b"<!doctype html><html><body>403 Forbidden</body></html>",
    );

    let result = backend.save_captured_video(&meta("错误页"), &temp);
    assert!(
        matches!(result, Err(CoreError::Unsupported(_))),
        "{result:?}"
    );
    assert!(!temp.exists(), "失败时应删除临时文件");
    assert!(staging_is_empty(&library), "失败时 staging 应清理干净");
    assert_eq!(backend.counts().unwrap().all, 0);
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(page.total, 0);
}

#[test]
fn captured_empty_file_is_rejected_and_cleaned_up() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let temp = upload_temp(&library, "upload-1.part", b"");

    let result = backend.save_captured_video(&meta("空"), &temp);
    assert!(matches!(result, Err(CoreError::Unsupported(_))));
    assert!(!temp.exists());
    assert!(staging_is_empty(&library));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn captured_video_is_unsupported_on_this_platform() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let sample = fs::read(fixture("sample.mp4")).unwrap();
    let temp = upload_temp(&library, "upload-1.part", &sample);

    let result = backend.save_captured_video(&meta("视频"), &temp);
    assert!(matches!(result, Err(CoreError::Unsupported(_))));
    assert!(!temp.exists());
    assert!(staging_is_empty(&library));
}
