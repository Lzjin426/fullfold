//! Catalog 按同步范围构建/发布回归：未选分类零预览零分片零上传，远端既有未选分片保留。
//!
//! 图库与配置目录均在临时目录；远端为 locish `tests/support/catalog_stub.rs` loopback stub。

use std::fs;

use fullfold_core::sync::*;
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold,
};

#[path = "support/catalog_stub.rs"]
mod catalog_stub;

use catalog_stub::*;

fn capture_article(backend: &Fullfold, title: &str, markdown: &str) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{title}"),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            excerpt: Some("摘要".to_string()),
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<html><body><h1>{title}</h1><p>正文</p></body></html>"),
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("捕获文章");
    assert!(report.failed.is_empty());
    report.items[0].clone()
}

fn manifest_shards(stub: &Stub, library_id: &str) -> Vec<CatalogShard> {
    let bytes = stub.catalog_bytes().expect("catalog manifest 应已发布");
    let manifest = parse_catalog_manifest(&bytes, Some(library_id)).unwrap();
    manifest
        .shards
        .iter()
        .map(|reference| {
            let shard_bytes = stub
                .object(&format!("o/{}", reference.sha256))
                .expect("分片对象应存在");
            parse_catalog_shard(&shard_bytes, Some(library_id)).unwrap()
        })
        .collect()
}

#[test]
fn unselected_categories_produce_zero_preview_shard_or_catalog_puts() {
    for mode in [Mode::Worker, Mode::S3] {
        // 只选剪藏：图像不生成预览/不上传/不进 catalog。
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        let image_ids = setup_library(&root);
        let backend = Fullfold::open(&root).unwrap();
        let article_id = capture_article(&backend, "范围剪藏", "# 剪藏正文\n");
        let stub = Stub::start(mode);
        let eng = engine(&root, &config);
        let library_id = eng.library_id().to_string();
        let catalog_library_id = stub.catalog_library_id(&library_id);
        let now = 1_800_000_000_000_i64;
        let clips_only = SyncScope {
            images: false,
            clips: true,
            videos: false,
        };
        eng.save_scope(clips_only, SyncStartState::Started).unwrap();
        let remote: Box<dyn SyncRemote> = match mode {
            Mode::Worker => Box::new(stub.worker_remote()),
            Mode::S3 => Box::new(stub.s3_remote()),
            Mode::WebDav => Box::new(stub.webdav_remote()),
        };
        let outcome = eng.sync_once(remote.as_ref(), now).unwrap();
        assert!(matches!(outcome.status, SyncOutcomeStatus::Uploaded { .. }));
        let shards = manifest_shards(&stub, &catalog_library_id);
        let items: Vec<&CatalogItem> = shards.iter().flat_map(|s| s.items.iter()).collect();
        assert!(
            items.iter().any(|item| item.id == article_id),
            "所选剪藏应进入 catalog：{items:?}"
        );
        assert!(
            items.iter().all(|item| item.kind == CatalogItemKind::Article),
            "未选分类不应进入 catalog：{items:?}"
        );
        for image_id in &image_ids {
            assert!(items.iter().all(|item| item.id != *image_id));
        }
        // 全量构建（含图像）中图像预览 sha 不得被 PUT。
        let full = build_catalog(&root, &catalog_library_id, now).unwrap();
        let scoped = build_catalog_scoped(&root, &catalog_library_id, now, &clips_only).unwrap();
        assert!(full.previews.len() > scoped.previews.len());
        for sha in full.previews.keys() {
            if !scoped.previews.contains_key(sha) {
                assert_eq!(
                    stub.put_counts_for_sha(sha),
                    0,
                    "未选图像预览不得上传（mode={} sha={sha}）",
                    stub_mode(mode)
                );
            }
        }
        assert!(scoped.previews.is_empty(), "剪藏无预览");

        // 对称：只选图像，不选剪藏。
        let tmp2 = tempfile::tempdir().unwrap();
        let root2 = tmp2.path().join("lib");
        let config2 = tmp2.path().join("config");
        let image_ids2 = setup_library(&root2);
        let backend2 = Fullfold::open(&root2).unwrap();
        let article_id2 = capture_article(&backend2, "不选剪藏", "# 不应进目录\n");
        let stub2 = Stub::start(mode);
        let eng2 = engine(&root2, &config2);
        let catalog_library_id2 = stub2.catalog_library_id(eng2.library_id());
        let images_only = SyncScope {
            images: true,
            clips: false,
            videos: false,
        };
        eng2.save_scope(images_only, SyncStartState::Started).unwrap();
        let remote2: Box<dyn SyncRemote> = match mode {
            Mode::Worker => Box::new(stub2.worker_remote()),
            Mode::S3 => Box::new(stub2.s3_remote()),
            Mode::WebDav => Box::new(stub2.webdav_remote()),
        };
        eng2.sync_once(remote2.as_ref(), now).unwrap();
        let shards2 = manifest_shards(&stub2, &catalog_library_id2);
        let items2: Vec<&CatalogItem> = shards2.iter().flat_map(|s| s.items.iter()).collect();
        assert!(items2.iter().all(|item| item.kind == CatalogItemKind::Image));
        for id in &image_ids2 {
            assert!(items2.iter().any(|item| item.id == *id));
        }
        assert!(items2.iter().all(|item| item.id != article_id2));
        let full2 = build_catalog(&root2, &catalog_library_id2, now).unwrap();
        let scoped2 = build_catalog_scoped(&root2, &catalog_library_id2, now, &images_only).unwrap();
        for sha in full2.previews.keys() {
            if !scoped2.previews.contains_key(sha) {
                assert_eq!(stub2.put_counts_for_sha(sha), 0);
            }
        }
    }
}

fn stub_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Worker => "worker",
        Mode::S3 => "s3",
        Mode::WebDav => "webdav",
    }
}

#[test]
fn publish_preserves_remote_unselected_shards_without_reuploading_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    let image_ids = setup_library(&root);
    let stub = Stub::start(Mode::S3);
    let eng = engine(&root, &config);
    let library_id = eng.library_id().to_string();
    let catalog_library_id = stub.catalog_library_id(&library_id);
    let now = 1_800_000_000_000_i64;
    let images_only = SyncScope {
        images: true,
        clips: false,
        videos: false,
    };
    eng.save_scope(images_only, SyncStartState::Started).unwrap();
    let remote = stub.s3_remote();
    eng.sync_once(&remote, now).unwrap();
    let first_shards = manifest_shards(&stub, &catalog_library_id);
    assert_eq!(first_shards.len(), 1);
    assert!(first_shards[0].items.iter().all(|i| i.kind == CatalogItemKind::Image));
    let image_shard_sha = manifest_shards_ref(&stub, &catalog_library_id)[0].sha256.clone();
    let image_preview_shas: Vec<String> = first_shards[0]
        .items
        .iter()
        .filter_map(|item| item.preview.as_ref().map(|p| p.sha256.clone()))
        .collect();
    assert!(!image_preview_shas.is_empty());
    let image_puts: Vec<usize> = image_preview_shas
        .iter()
        .map(|sha| stub.put_counts_for_sha(sha))
        .collect();

    // 新增剪藏并切到只选剪藏：旧图像分片整片属于未选分类→保留引用且不重传。
    let backend = Fullfold::open(&root).unwrap();
    let article_id = capture_article(&backend, "后加剪藏", "# 正文\n");
    let clips_only = SyncScope {
        images: false,
        clips: true,
        videos: false,
    };
    eng.save_scope(clips_only, SyncStartState::Started).unwrap();
    eng.sync_once(&remote, now + 1000).unwrap();
    let refs = manifest_shards_ref(&stub, &catalog_library_id);
    assert_eq!(refs.len(), 2, "应为旧未选分片 + 新所选分片：{refs:?}");
    assert!(refs.iter().any(|r| r.sha256 == image_shard_sha));
    let shards = manifest_shards(&stub, &catalog_library_id);
    let all_ids: Vec<&str> = shards
        .iter()
        .flat_map(|s| s.items.iter().map(|i| i.id.as_str()))
        .collect();
    for id in &image_ids {
        assert!(all_ids.contains(&id.as_str()), "远端既有未选条目不应被抹掉");
    }
    assert!(shards.iter().any(|s| s.items.iter().any(|i| i.id == article_id)));
    for (sha, before) in image_preview_shas.iter().zip(image_puts.iter()) {
        assert_eq!(
            stub.put_counts_for_sha(sha),
            *before,
            "旧未选预览不得重传"
        );
    }
    assert_eq!(
        stub.put_counts_for_sha(&image_shard_sha),
        1,
        "旧未选分片不得重传"
    );
}

fn manifest_shards_ref(stub: &Stub, library_id: &str) -> Vec<CatalogShardRef> {
    let bytes = stub.catalog_bytes().expect("catalog manifest");
    let manifest = parse_catalog_manifest(&bytes, Some(library_id)).unwrap();
    manifest.shards
}
