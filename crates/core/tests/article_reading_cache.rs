//! 309：公开投影缓存失效、快照按需校验与隔离边界回归。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, ItemId,
};
use sha2::{Digest, Sha256};

const NOTE_ID: &str = "6b2a736d000000000902d745";

fn clean_url() -> String {
    format!("https://www.xiaohongshu.com/explore/{NOTE_ID}")
}

fn deep_encode(value: &str, layers: usize) -> String {
    let bytes = value.as_bytes();
    let mut out = String::new();
    for &byte in bytes {
        out.push('%');
        for _ in 1..layers {
            out.push_str("25");
        }
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02X}");
    }
    out
}

fn sha256_file(path: &Path) -> [u8; 32] {
    Sha256::digest(fs::read(path).unwrap()).into()
}

fn item_dir_of(root: &Path, id: &str) -> PathBuf {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let json = dir.join("item.json");
        if json.is_file() {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&fs::read(&json).unwrap())
                && value["id"].as_str() == Some(id)
            {
                return dir;
            }
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    stack.push(entry.path());
                }
            }
        }
    }
    panic!("找不到条目目录 {id}");
}

fn capture_payload(markdown: &str, html: &str) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/cache-309".to_string(),
            title: "缓存测试文章".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: html.to_string(),
            text: markdown.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn open_with_article(markdown: &str, html: &str) -> (tempfile::TempDir, Fullfold, ItemId, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let report = lib
        .save_capture(&capture_payload(markdown, html), &mut |_| {})
        .unwrap();
    let id = report.items[0].clone();
    let dir = item_dir_of(&root, &id);
    (tmp, lib, id, dir)
}

#[test]
fn article_reading_cache_hits_and_invalidates_on_content_or_quarantine_changes() {
    let (tmp, lib, id, dir) = open_with_article(
        "# 缓存正文\n\n安全内容 https://example.com/a?q=1\n",
        "<!doctype html><html><body><p>安全快照</p></body></html>",
    );
    let content_path = dir.join("files/content.md");
    let item_json_path = dir.join("item.json");
    let snapshot_path = dir.join("files/snapshot.html");
    let content_before = sha256_file(&content_path);
    let item_before = sha256_file(&item_json_path);
    let snapshot_before = sha256_file(&snapshot_path);

    // 首次与二次读取均走公开投影，快照未在校验前暴露路径。
    for _ in 0..2 {
        let reading = lib.article_reading(&id).unwrap();
        assert!(reading.quarantine.is_none());
        let markdown = reading.markdown.as_deref().expect("应返回投影后的正文");
        assert!(markdown.contains("缓存正文"));
        assert!(reading.snapshot.is_none(), "未按需校验前不得返回快照路径");
        assert!(reading.snapshot_available);
    }
    let snap = lib.article_snapshot(&id).unwrap();
    assert!(snap.quarantine.is_none());
    assert_eq!(snap.snapshot.as_deref(), Some(snapshot_path.as_path()));
    // 再次按需校验：内容哈希未变，命中缓存仍返回已校验路径。
    let snap_again = lib.article_snapshot(&id).unwrap();
    assert_eq!(snap_again.snapshot, snap.snapshot);
    assert_eq!(sha256_file(&content_path), content_before);
    assert_eq!(sha256_file(&item_json_path), item_before);
    assert_eq!(sha256_file(&snapshot_path), snapshot_before);

    // 同长度内容变化：哈希必须失效并重新校验，不能返回旧缓存。
    let changed = "# 缓存正文\n\n变更内容 https://example.com/b?q=2\n";
    assert_eq!(changed.len(), fs::read_to_string(&content_path).unwrap().len());
    fs::write(&content_path, changed).unwrap();
    let reading = lib.article_reading(&id).unwrap();
    assert_eq!(
        reading.markdown.as_deref(),
        Some(changed),
        "内容变化后必须重新投影而不是命中旧缓存"
    );

    // 写入深编码敏感正文：必须隔离且不携带原文。
    let secret = "SECRET_CACHE_CONTENT_309";
    let deep = deep_encode(
        &format!("{}?xsec_token={secret}&foo=1", clean_url()),
        48,
    );
    fs::write(&content_path, format!("# 旧正文\n\n{deep}\n")).unwrap();
    let reading = lib.article_reading(&id).unwrap();
    assert!(reading.quarantine.is_some(), "深层编码正文必须隔离");
    assert!(reading.markdown.is_none());
    assert!(reading.snapshot.is_none());
    assert!(!format!("{reading:?}").contains(secret));

    // 恢复安全正文并清空缓存；再改 item.json 元数据触发旧隔离记录隔离，必须立即失效。
    fs::write(
        &content_path,
        "# 缓存正文\n\n再次安全 https://example.com/c?q=3\n",
    )
    .unwrap();
    assert!(lib.article_reading(&id).unwrap().markdown.is_some());

    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&item_json_path).unwrap()).unwrap();
    json["excerpt"] = serde_json::Value::String(format!(
        "旧摘要 {}",
        deep_encode(
            &format!("{}?xsec_token=SECRET_CACHE_META_309", clean_url()),
            48
        )
    ));
    fs::write(&item_json_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let meta_before = sha256_file(&item_json_path);
    let reading = lib.article_reading(&id).unwrap();
    assert!(
        matches!(
            reading.quarantine,
            Some(fullfold_core::QuarantineReason::OpaqueEncoding)
        ),
        "item.json 元数据隔离记录变化后必须立即重新隔离"
    );
    assert!(reading.markdown.is_none());
    assert!(lib.article_snapshot(&id).unwrap().snapshot.is_none());
    assert!(!format!("{reading:?}").contains("SECRET_CACHE_META_309"));
    // 公开读取不改写旧 item.json / 旧正文 / 旧快照字节。
    assert_eq!(sha256_file(&item_json_path), meta_before);
    assert_eq!(sha256_file(&snapshot_path), snapshot_before);
    drop(tmp);
}

#[test]
fn article_snapshot_is_lazy_validated_and_revalidates_after_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let report = lib
        .save_capture(
            &capture_payload(
                "# 懒校验快照\n\n正文安全 https://example.com/lazy\n",
                "<!doctype html><html><body><p>TOKEN_RAW_SECRET</p></body></html>",
            ),
            &mut |_| {},
        )
        .unwrap();
    let id = report.items[0].clone();
    let dir = item_dir_of(&root, &id);
    let snapshot_path = dir.join("files/snapshot.html");

    // 放入深编码隔离快照：正文读取不应被快照扫描阻塞，也不得暴露路径。
    let secret = "SECRET_LAZY_SNAP_309";
    let bad_snapshot = deep_encode(
        &format!("{}?xsec_token={secret}&foo=1", clean_url()),
        48,
    );
    fs::write(&snapshot_path, format!("<html><body>{bad_snapshot}</body></html>")).unwrap();
    let snapshot_before = sha256_file(&snapshot_path);
    let reading = lib.article_reading(&id).unwrap();
    assert!(reading.quarantine.is_none(), "正文安全，快照隔离按需处理");
    assert!(reading.markdown.as_deref().unwrap().contains("懒校验快照"));
    assert!(reading.snapshot.is_none(), "未校验前不得暴露快照路径");
    assert!(reading.snapshot_available);

    let snap = lib.article_snapshot(&id).unwrap();
    assert!(snap.quarantine.is_some(), "隔离快照必须拒绝暴露路径");
    assert!(snap.snapshot.is_none());
    assert!(!format!("{snap:?}").contains(secret));
    assert_eq!(sha256_file(&snapshot_path), snapshot_before, "读取不改写旧快照字节");

    // 快照改为可安全清洗内容：重新校验后命中缓存并返回路径。
    fs::write(
        &snapshot_path,
        format!(
            "<!doctype html><html><body><a href=\"{}?xsec_token=SECRET_SAFE_309&foo=1\">ok</a></body></html>",
            clean_url()
        ),
    )
    .unwrap();
    let snap = lib.article_snapshot(&id).unwrap();
    assert!(snap.quarantine.is_none());
    assert_eq!(snap.snapshot.as_deref(), Some(snapshot_path.as_path()));
    let snap_hit = lib.article_snapshot(&id).unwrap();
    assert_eq!(snap_hit.snapshot, snap.snapshot);

    // 快照再次变化为不透明隔离内容：缓存必须失效。
    fs::write(&snapshot_path, format!("<html><body>{bad_snapshot}</body></html>")).unwrap();
    let snap_bad = lib.article_snapshot(&id).unwrap();
    assert!(snap_bad.snapshot.is_none());
    assert!(snap_bad.quarantine.is_some());
}
