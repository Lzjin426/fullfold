//! Catalog 发布失败隔离与 Worker CAS 冲突回归。
//!
//! 共享 loopback stub 位于 `tests/support/catalog_stub.rs`；全部图库与配置目录
//! 都在临时目录，不访问外网、不读写真实图库。

use std::fs;

use fullfold_core::sync::*;
use serde_json::Value;

#[path = "support/catalog_stub.rs"]
mod catalog_stub;

use catalog_stub::*;

#[test]
fn catalog_publish_failures_never_block_sync_and_retry_next_time() {
    // (a) manifest PUT 500：主同步成功，下次补齐。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start(Mode::Worker);
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let now = 1_800_000_000_000_i64;
        stub.fail_catalog_put_times(1);
        let outcome = engine.sync_once(&remote, now).expect("manifest 500 不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert!(stub.catalog_bytes().is_none(), "manifest 写入失败时不得出现清单");
        let state: Value =
            serde_json::from_slice(&fs::read(engine.paths().catalog_state_path()).unwrap()).unwrap();
        assert!(state["last_manifest_etag"].is_null(), "失败时不得记录已发布 etag");
        assert!(!state["uploaded_blobs"].as_array().unwrap().is_empty());

        let next = engine.sync_once(&remote, now + 1000).expect("下次同步补齐");
        assert_eq!(next.status, SyncOutcomeStatus::UpToDate);
        assert_published(&stub, &root, &library_id, now + 1000);
    }

    // (b) 单个预览 PUT 失败：其余预览/分片继续上传，不发布 manifest，下次补齐。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start(Mode::Worker);
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let now = 1_800_000_000_000_i64;
        let expected = build_catalog(&root, &library_id, now).unwrap();
        let failed_preview = expected.previews.keys().next().unwrap().clone();
        assert!(expected.previews.len() >= 2);
        stub.fail_object_put_once(&failed_preview);

        let outcome = engine.sync_once(&remote, now).expect("预览失败不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert!(stub.catalog_bytes().is_none(), "预览缺失时不得发布 manifest");
        assert!(stub.object(&format!("o/{failed_preview}")).is_none());
        for sha in expected.previews.keys().filter(|sha| **sha != failed_preview) {
            assert!(stub.object(&format!("o/{sha}")).is_some(), "其余预览应继续上传");
        }
        for reference in &expected.manifest.shards {
            assert!(stub.object(&format!("o/{}", reference.sha256)).is_some(), "分片应上传");
        }
        let state: Value =
            serde_json::from_slice(&fs::read(engine.paths().catalog_state_path()).unwrap()).unwrap();
        let uploaded: Vec<&str> = state["uploaded_blobs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(!uploaded.contains(&failed_preview.as_str()));
        assert!(state["last_manifest_etag"].is_null());

        engine.sync_once(&remote, now + 1000).expect("下次同步补齐预览与 manifest");
        assert_published(&stub, &root, &library_id, now + 1000);
        assert_eq!(stub.put_counts_for_sha(&failed_preview), 2, "失败后应重传一次并成功");
    }

    // (c) 旧 Worker 无 /v1/catalog：GET 404 not_found 视为不支持，静默跳过且零额外上传。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start_with(StubConfig {
            mode: Mode::Worker,
            catalog_supported: false,
            always_conflict_catalog_put: false,
        });
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let now = 1_800_000_000_000_i64;
        let expected = build_catalog(&root, &library_id, now).unwrap();
        let outcome = engine.sync_once(&remote, now).expect("旧 Worker 必须正常同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_eq!(stub.catalog_put_calls(), 0, "不支持时不得尝试写 manifest");
        assert!(stub.catalog_bytes().is_none());
        for sha in expected.previews.keys() {
            assert_eq!(stub.put_counts_for_sha(sha), 0, "不支持时不得上传预览");
        }
        let state_path = engine.paths().catalog_state_path();
        if state_path.is_file() {
            let state: Value = serde_json::from_slice(&fs::read(state_path).unwrap()).unwrap();
            assert!(state["last_manifest_etag"].is_null());
        }
    }
}

#[test]
fn catalog_publish_cas_conflict_retries_or_abandons() {
    // (a) 远端已有同库较旧清单：409 后带当前 etag 重试成功。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start(Mode::Worker);
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let now = 1_800_000_000_000_i64;
        stub.seed_catalog(&library_id, now - 5000);
        let outcome = engine.sync_once(&remote, now).expect("CAS 重试不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_published(&stub, &root, &library_id, now);
        assert_eq!(stub.catalog_put_calls(), 2, "首次 409 后重试一次成功");
    }

    // (b) 远端已有同库更新清单：放弃覆盖，不失败主同步。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start(Mode::Worker);
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let now = 1_800_000_000_000_i64;
        stub.seed_catalog(&library_id, now + 5000);
        let outcome = engine.sync_once(&remote, now).expect("放弃发布不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_eq!(stub.catalog_put_calls(), 1, "同库更新清单存在时应立即放弃");
        let published = stub.catalog_bytes().unwrap();
        let parsed = parse_catalog_manifest(&published, Some(&library_id)).unwrap();
        assert_eq!(parsed.generated_at_ms, now + 5000, "不得覆盖更新清单");
        let state: Value =
            serde_json::from_slice(&fs::read(engine.paths().catalog_state_path()).unwrap()).unwrap();
        assert!(state["last_manifest_etag"].is_null());
    }

    // (c) 持续 409：最多重试 3 次后放弃，仍不影响主同步。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start_with(StubConfig {
            mode: Mode::Worker,
            catalog_supported: true,
            always_conflict_catalog_put: true,
        });
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let now = 1_800_000_000_000_i64;
        stub.seed_catalog(&library_id, now - 5000);
        let outcome = engine.sync_once(&remote, now).expect("重试耗尽不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_eq!(stub.catalog_put_calls(), 4, "首次 + 最多 3 次重试");
        let published = stub.catalog_bytes().unwrap();
        let parsed = parse_catalog_manifest(&published, Some(&library_id)).unwrap();
        assert_eq!(parsed.generated_at_ms, now - 5000);
    }
}
