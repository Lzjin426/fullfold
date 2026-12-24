//! Catalog 发布链路集成回归（三后端发布与增量去重）。
//!
//! 共享 loopback stub 位于 `tests/support/catalog_stub.rs`；全部图库与配置目录
//! 都在临时目录，不访问外网、不读写真实图库。

use std::fs;

use fullfold_core::sync::*;
use fullfold_core::{Backend, Fullfold, Patch};
use serde_json::Value;

#[path = "support/catalog_stub.rs"]
mod catalog_stub;

use catalog_stub::*;

#[test]
fn catalog_publish_roundtrip_all_backends() {
    for mode in [Mode::Worker, Mode::S3, Mode::WebDav] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start(mode);
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let catalog_library_id = stub.catalog_library_id(&library_id);
        if mode == Mode::Worker {
            assert_ne!(
                catalog_library_id, library_id,
                "Worker catalog 必须使用服务端签发 library_id，而非桌面本地 id"
            );
        }
        let now = 1_800_000_000_000_i64;
        let outcome = match mode {
            Mode::Worker => engine.sync_once(&stub.worker_remote(), now),
            Mode::S3 => engine.sync_once(&stub.s3_remote(), now),
            Mode::WebDav => engine.sync_once(&stub.webdav_remote(), now),
        }
        .expect("主同步必须成功");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_eq!(outcome.seq, Some(1));
        assert_published(&stub, &root, &catalog_library_id, now);

        let state_path = engine.paths().catalog_state_path();
        assert!(
            state_path.to_string_lossy().contains(&library_id),
            "增量状态路径仍按本地 library_id 的 SyncPaths 存放"
        );
        let state: Value = serde_json::from_slice(&fs::read(&state_path).expect("状态文件存在"))
            .expect("状态 JSON");
        let etag = stub.catalog_etag().unwrap();
        assert_eq!(state["last_manifest_etag"].as_str(), Some(etag.as_str()));
        let uploaded: Vec<&str> = state["uploaded_blobs"]
            .as_array()
            .expect("uploaded_blobs 数组")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let built = build_catalog(&root, &catalog_library_id, now).unwrap();
        for sha in built.previews.keys() {
            assert!(uploaded.contains(&sha.as_str()), "预览 sha 应记录在状态中");
        }
        for reference in &built.manifest.shards {
            assert!(uploaded.contains(&reference.sha256.as_str()), "分片 sha 应记录在状态中");
        }
    }
}

#[test]
fn catalog_publish_incremental_skips_uploaded_blobs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    let ids = setup_library(&root);
    let stub = Stub::start(Mode::Worker);
    let remote = stub.worker_remote();
    let engine = engine(&root, &config);
    let library_id = engine.library_id().to_string();
    let catalog_library_id = stub.catalog_library_id(&library_id);
    let now = 1_800_000_000_000_i64;

    engine.sync_once(&remote, now).expect("首次同步");
    let built1 = build_catalog(&root, &catalog_library_id, now).unwrap();
    let mut preview_shas: Vec<String> = built1.previews.keys().cloned().collect();
    preview_shas.sort();
    for sha in &preview_shas {
        assert_eq!(stub.put_counts_for_sha(sha), 1, "首次应上传预览 {sha}");
    }
    for reference in &built1.manifest.shards {
        assert_eq!(stub.put_counts_for_sha(&reference.sha256), 1);
    }
    let object_puts_after_first = stub.total_object_puts();

    // 第二次同步无改动：仅重写 manifest，不重复上传任何预览/分片。
    engine.sync_once(&remote, now + 1000).expect("第二次同步");
    assert_eq!(
        stub.total_object_puts(),
        object_puts_after_first,
        "无改动时不得再上传任何 o/ 对象"
    );
    for sha in &preview_shas {
        assert_eq!(stub.put_counts_for_sha(sha), 1);
    }
    assert_eq!(stub.catalog_put_calls(), 2, "每次成功同步各发布一次 manifest");
    let published = stub.catalog_bytes().unwrap();
    let parsed = parse_catalog_manifest(&published, Some(&catalog_library_id)).unwrap();
    assert_eq!(parsed.generated_at_ms, now + 1000);

    // 修改条目标题：分片变化、预览内容不变，只上传新分片。
    {
        let backend = Fullfold::open(&root).unwrap();
        backend
            .patch(
                &ids[0],
                &Patch {
                    title: Some("修改后的标题".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    engine.sync_once(&remote, now + 2000).expect("第三次同步");
    let built3 = build_catalog(&root, &catalog_library_id, now + 2000).unwrap();
    for sha in &preview_shas {
        assert_eq!(stub.put_counts_for_sha(sha), 1, "已有预览不得重复上传 {sha}");
    }
    let new_shard = &built3.manifest.shards[0].sha256;
    assert_ne!(new_shard, &built1.manifest.shards[0].sha256);
    assert_eq!(stub.put_counts_for_sha(new_shard), 1, "新分片应上传一次");
    let parsed =
        parse_catalog_manifest(&stub.catalog_bytes().unwrap(), Some(&catalog_library_id)).unwrap();
    assert_eq!(parsed.generated_at_ms, now + 2000);
    assert_eq!(parsed.shards[0].sha256, *new_shard);
}
