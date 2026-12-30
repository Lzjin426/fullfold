//! 重抓崩溃恢复回归：已提交不误回滚、未提交安全回滚、回滚失败保留 journal/prev。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::recapture::RecaptureChoice;
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
};
use sha2::{Digest, Sha256};

const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn payload(title: &str, url: &str, markdown: &str, refresh: bool) -> CapturePayload {
    CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("作者".to_string()),
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: vec![CaptureImage {
            url: "https://example.com/inline.png".to_string(),
            alt: "图".to_string(),
            caption: String::new(),
            width: 1,
            height: 1,
            role: "inline".to_string(),
            data_base64: Some(format!("data:image/png;base64,{TINY_PNG_B64}")),
            live_video_url: None,
            live_video_data_base64: None,
            exif: None,
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: String::new(),
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: Vec::new(),
        folders: Vec::new(),
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    }
}

fn capture_article(backend: &Fullfold, title: &str, url: &str, markdown: &str) -> String {
    let report = backend
        .save_capture(&payload(title, url, markdown, false), &mut |_| {})
        .unwrap();
    assert_eq!(report.accepted, 1, "failed={:?}", report.failed);
    report.items[0].clone()
}

fn item_dir(backend: &Fullfold, id: &String) -> PathBuf {
    let original = backend.original_path(id).unwrap();
    let mut dir = original.parent().unwrap().to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir.parent().expect("original_path 必须在条目目录内").to_path_buf();
    }
    dir
}

fn sha_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn copy_file(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::copy(src, dst).unwrap();
}

fn write_journal(
    library: &Path,
    id: &str,
    added_at: i64,
    stamp: &str,
    content_sha: Option<&str>,
    item_sha: Option<&str>,
) {
    let mut doc = serde_json::json!({
        "format": 2,
        "item_id": id,
        "added_at": added_at,
        "stamp": stamp,
    });
    if let Some(content) = content_sha {
        doc["content_sha256"] = serde_json::Value::String(content.to_string());
    }
    if let Some(item) = item_sha {
        doc["item_sha256"] = serde_json::Value::String(item.to_string());
    }
    fs::write(
        library.join(".fullfold/recapture.journal"),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
}

#[test]
fn committed_recapture_is_kept_when_item_sha256_is_raw_markdown_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let url = "https://example.com/recapture-commit";
    let id = capture_article(
        &backend,
        "旧标题",
        url,
        "# 旧标题\n\n旧正文提到旧潮汐。\n\n![旧图](https://example.com/inline.png)",
    );
    let dir = item_dir(&backend, &id);
    let old_content = fs::read(dir.join("files/content.md")).unwrap();
    let added_at = backend.item(&id).unwrap().added_at;

    let report = backend
        .apply_article_recapture(
            &id,
            &payload(
                "新标题",
                url,
                "# 新标题\n\n新正文提到珊瑚礁。\n\n![新图](https://example.com/inline.png)",
                true,
            ),
            RecaptureChoice::Overwrite,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.items, vec![id.clone()]);

    // 重写后的 content.md 已本地化图片 URL，与原始 payload markdown 的 item.sha256 不同。
    let new_content = fs::read(dir.join("files/content.md")).unwrap();
    let new_item_json = fs::read(dir.join("item.json")).unwrap();
    let parsed_item: serde_json::Value = serde_json::from_slice(&new_item_json).unwrap();
    assert_ne!(
        sha_hex(&new_content),
        parsed_item["sha256"].as_str().unwrap(),
        "回归前提：正文内容哈希与原始 payload markdown 哈希语义不同"
    );

    let stamp = "commit01";
    let prev = dir.join(format!(".recapture-prev-{stamp}"));
    copy_file(
        &dir.join("files/content.md"),
        &prev.join("content.md"),
    );
    // 用旧正文放到 prev，模拟「已提交新版本但 journal/prev 未清理就崩溃」。
    fs::write(prev.join("content.md"), &old_content).unwrap();
    drop(backend);

    write_journal(
        &library,
        &id,
        added_at,
        stamp,
        Some(&sha_hex(&new_content)),
        Some(&sha_hex(&new_item_json)),
    );

    let reopened = Fullfold::open(&library).unwrap();
    let after = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(after.contains("珊瑚礁"), "已提交新正文不得被回滚：{after}");
    assert!(!after.contains("旧潮汐"));
    assert!(!prev.exists(), "确认已提交后应清理 prev");
    assert!(!library.join(".fullfold/recapture.journal").exists());
    assert_eq!(reopened.item(&id).unwrap().title, "新标题");
}

#[test]
fn uncommitted_recapture_with_markers_rolls_back_files_and_keeps_old_item() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id = capture_article(
        &backend,
        "旧标题",
        "https://example.com/recapture-rollback",
        "# 旧标题\n\n旧正文一直完整。",
    );
    let dir = item_dir(&backend, &id);
    let old_content = fs::read(dir.join("files/content.md")).unwrap();
    let old_item_json = fs::read(dir.join("item.json")).unwrap();
    let added_at = backend.item(&id).unwrap().added_at;
    let stamp = "rollback1";
    let prev = dir.join(format!(".recapture-prev-{stamp}"));
    let stage = dir.join(format!(".recapture-stage-{stamp}"));
    copy_file(&dir.join("files/content.md"), &prev.join("content.md"));
    drop(backend);

    // 模拟崩溃：旧 files 在 prev、新 files 已就位、item.json 还是旧的、journal 含新正文哈希。
    let new_content = b"# \xe6\x96\xb0\xe6\xad\xa3\xe6\x96\x87\n\n\xe5\x8d\x8a\xe5\xa5\x97\xe6\x96\xb0\xe6\xad\xa3\xe6\x96\x87\xe3\x80\x82";
    fs::write(dir.join("files/content.md"), new_content).unwrap();
    fs::create_dir_all(stage.join("files")).unwrap();
    fs::write(stage.join("files/content.md"), new_content).unwrap();
    write_journal(
        &library,
        &id,
        added_at,
        stamp,
        Some(&sha_hex(new_content)),
        Some(&"0".repeat(64)),
    );

    let reopened = Fullfold::open(&library).unwrap();
    assert_eq!(fs::read(dir.join("files/content.md")).unwrap(), old_content);
    assert_eq!(fs::read(dir.join("item.json")).unwrap(), old_item_json);
    assert!(!prev.exists());
    assert!(!stage.exists(), "回滚完成后应清理暂存目录");
    assert!(!library.join(".fullfold/recapture.journal").exists());
    assert_eq!(reopened.item(&id).unwrap().title, "旧标题");
}

#[test]
fn failed_rollback_keeps_journal_prev_and_stage_for_next_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id = capture_article(
        &backend,
        "旧标题",
        "https://example.com/recapture-retry",
        "# 旧标题\n\n旧正文保留用于回滚重试。",
    );
    let dir = item_dir(&backend, &id);
    let old_content = fs::read(dir.join("files/content.md")).unwrap();
    let added_at = backend.item(&id).unwrap().added_at;
    let stamp = "retry01";
    let prev = dir.join(format!(".recapture-prev-{stamp}"));
    let stage = dir.join(format!(".recapture-stage-{stamp}"));
    let files = dir.join("files");
    drop(backend);

    // 旧 files 在 prev；当前 files 路径被同名的普通文件占住，回滚删除/改名必然失败。
    fs::rename(&files, &prev).unwrap();
    fs::write(&files, b"not-a-directory").unwrap();
    fs::create_dir_all(stage.join("files")).unwrap();
    fs::write(stage.join("files/content.md"), b"staged").unwrap();
    write_journal(
        &library,
        &id,
        added_at,
        stamp,
        Some(&sha_hex(b"uncommitted-new-content")),
        Some(&"1".repeat(64)),
    );

    let failed = Fullfold::open(&library);
    assert!(
        failed.is_err(),
        "回滚失败必须向上报错: journal={} prev={} stage={} files_is_file={}",
        library.join(".fullfold/recapture.journal").is_file(),
        prev.is_dir(),
        stage.is_dir(),
        files.is_file()
    );
    drop(failed);
    assert!(library.join(".fullfold/recapture.journal").is_file(), "回滚失败不得删除 journal");
    assert!(prev.is_dir(), "回滚失败必须保留完整上一版 prev");
    assert_eq!(fs::read(prev.join("content.md")).unwrap(), old_content);
    assert!(stage.is_dir(), "回滚失败不得清理 stage");

    // 排除障碍后重新打开：下一次恢复能成功回滚并清理 journal/prev/stage。
    fs::remove_file(&files).unwrap();
    let reopened = Fullfold::open(&library).unwrap();
    assert_eq!(fs::read(files.join("content.md")).unwrap(), old_content);
    assert!(!prev.exists());
    assert!(!stage.exists());
    assert!(!library.join(".fullfold/recapture.journal").exists());
    assert_eq!(reopened.item(&id).unwrap().title, "旧标题");
}
