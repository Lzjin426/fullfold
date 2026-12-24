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
        let catalog_library_id = stub.catalog_library_id(&library_id);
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
        assert_published(&stub, &root, &catalog_library_id, now + 1000);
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
        let catalog_library_id = stub.catalog_library_id(&library_id);
        let now = 1_800_000_000_000_i64;
        let expected = build_catalog(&root, &catalog_library_id, now).unwrap();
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
        assert_published(&stub, &root, &catalog_library_id, now + 1000);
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
            library_route_supported: true,
            server_library_id: "lib_worker_server_issued_01".to_string(),
        });
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let catalog_library_id = stub.catalog_library_id(&library_id);
        let now = 1_800_000_000_000_i64;
        let expected = build_catalog(&root, &catalog_library_id, now).unwrap();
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
        let catalog_library_id = stub.catalog_library_id(&library_id);
        let now = 1_800_000_000_000_i64;
        stub.seed_catalog(&catalog_library_id, now - 5000);
        let outcome = engine.sync_once(&remote, now).expect("CAS 重试不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_published(&stub, &root, &catalog_library_id, now);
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
        let catalog_library_id = stub.catalog_library_id(&library_id);
        let now = 1_800_000_000_000_i64;
        stub.seed_catalog(&catalog_library_id, now + 5000);
        let outcome = engine.sync_once(&remote, now).expect("放弃发布不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_eq!(stub.catalog_put_calls(), 1, "同库更新清单存在时应立即放弃");
        let published = stub.catalog_bytes().unwrap();
        let parsed = parse_catalog_manifest(&published, Some(&catalog_library_id)).unwrap();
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
            library_route_supported: true,
            server_library_id: "lib_worker_server_issued_01".to_string(),
        });
        let remote = stub.worker_remote();
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let catalog_library_id = stub.catalog_library_id(&library_id);
        let now = 1_800_000_000_000_i64;
        stub.seed_catalog(&catalog_library_id, now - 5000);
        let outcome = engine.sync_once(&remote, now).expect("重试耗尽不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        assert_eq!(stub.catalog_put_calls(), 4, "首次 + 最多 3 次重试");
        let published = stub.catalog_bytes().unwrap();
        let parsed = parse_catalog_manifest(&published, Some(&catalog_library_id)).unwrap();
        assert_eq!(parsed.generated_at_ms, now - 5000);
    }
}

fn read_catalog_state(engine: &SyncEngine) -> Value {
    serde_json::from_slice(&fs::read(engine.paths().catalog_state_path()).expect("状态文件存在"))
        .expect("状态 JSON")
}

fn write_catalog_state(engine: &SyncEngine, value: &Value) {
    fs::write(
        engine.paths().catalog_state_path(),
        serde_json::to_vec(value).expect("序列化状态"),
    )
    .expect("写入状态文件");
}

fn catalog_shas(root: &std::path::Path, catalog_library_id: &str, now: i64) -> Vec<String> {
    let built = build_catalog(root, catalog_library_id, now).expect("构建 catalog");
    let mut shas: Vec<String> = built.previews.keys().cloned().collect();
    for reference in &built.manifest.shards {
        shas.push(reference.sha256.clone());
    }
    shas
}

#[test]
fn catalog_publish_switches_remote_reuploads_all_blobs() {
    // (a) 自部署 Worker：同一图库、同一本地状态，切到新远端（新端口）→ 全部预览/分片重传。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub_a = Stub::start(Mode::Worker);
        let stub_b = Stub::start(Mode::Worker);
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let catalog_library_id = stub_a.catalog_library_id(&library_id);
        let now = 1_800_000_000_000_i64;
        engine.sync_once(&stub_a.worker_remote(), now).expect("远端 A 同步");
        assert_published(&stub_a, &root, &catalog_library_id, now);
        let fp_a = read_catalog_state(&engine)["remote_fingerprint"]
            .as_str()
            .expect("Worker 指纹应写入")
            .to_string();
        assert!(fp_a.starts_with("selfhost|"), "Worker 指纹前缀：{fp_a}");
        let shas = catalog_shas(&root, &catalog_library_id, now);
        assert!(!shas.is_empty());

        engine.sync_once(&stub_b.worker_remote(), now + 1000).expect("远端 B 同步");
        assert_published(&stub_b, &root, &catalog_library_id, now + 1000);
        for sha in &shas {
            assert_eq!(stub_b.put_counts_for_sha(sha), 1, "新远端必须重传 {sha}");
        }
        let state = read_catalog_state(&engine);
        let fp_b = state["remote_fingerprint"].as_str().unwrap().to_string();
        assert_ne!(fp_a, fp_b, "换远端后指纹必须变化");
        assert!(
            engine.paths().catalog_state_path().to_string_lossy().contains(&library_id),
            "状态文件仍按本地 library_id 存放"
        );
    }

    // (b) S3 → WebDAV：后端类型/地址变化同样重置增量并重传。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub_s3 = Stub::start(Mode::S3);
        let stub_dav = Stub::start(Mode::WebDav);
        let engine = engine(&root, &config);
        let library_id = engine.library_id().to_string();
        let now = 1_800_000_000_000_i64;
        engine.sync_once(&stub_s3.s3_remote(), now).expect("S3 同步");
        assert_published(&stub_s3, &root, &library_id, now);
        let fp_s3 = read_catalog_state(&engine)["remote_fingerprint"]
            .as_str()
            .expect("S3 指纹应写入")
            .to_string();
        assert!(fp_s3.starts_with("s3|"));
        assert!(!fp_s3.contains("alice-secret"), "指纹不得含密钥");
        assert!(!fp_s3.contains("alice-access"), "指纹不得含 Access Key");

        engine.sync_once(&stub_dav.webdav_remote(), now + 1000).expect("WebDAV 同步");
        assert_published(&stub_dav, &root, &library_id, now + 1000);
        let shas = catalog_shas(&root, &library_id, now + 1000);
        for sha in &shas {
            assert_eq!(stub_dav.put_counts_for_sha(sha), 1, "WebDAV 远端必须重传 {sha}");
        }
        let fp_dav = read_catalog_state(&engine)["remote_fingerprint"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(fp_dav.starts_with("webdav|"));
        assert!(!fp_dav.contains("app-password"), "指纹不得含密码");
        assert!(!fp_dav.contains("alice"), "指纹不得含用户名");
    }
}

#[test]
fn catalog_publish_remote_cleared_reuploads_everything_despite_state() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    setup_library(&root);
    let stub = Stub::start(Mode::Worker);
    let remote = stub.worker_remote();
    let engine = engine(&root, &config);
    let library_id = engine.library_id().to_string();
    let catalog_library_id = stub.catalog_library_id(&library_id);
    let now = 1_800_000_000_000_i64;
    engine.sync_once(&remote, now).expect("首次同步");
    assert_published(&stub, &root, &catalog_library_id, now);
    let shas = catalog_shas(&root, &catalog_library_id, now);
    for sha in &shas {
        assert_eq!(stub.put_counts_for_sha(sha), 1);
    }

    // 远端被清空（manifest 与对象全丢）但本地 catalog-state.json 原样保留。
    stub.clear_remote_catalog_and_objects();
    assert!(stub.catalog_bytes().is_none());
    let state_before = read_catalog_state(&engine);
    assert!(!state_before["uploaded_blobs"].as_array().unwrap().is_empty());

    engine.sync_once(&remote, now + 1000).expect("远端清空后再次同步");
    assert_published(&stub, &root, &catalog_library_id, now + 1000);
    for sha in &shas {
        assert_eq!(
            stub.put_counts_for_sha(sha),
            2,
            "远端被清空后必须重传 {sha}，不得被本地增量状态误跳过"
        );
    }
    let state_after = read_catalog_state(&engine);
    assert_eq!(
        state_after["last_manifest_etag"].as_str(),
        stub.catalog_etag().as_deref()
    );
}

#[test]
fn catalog_publish_fingerprint_and_state_schema_resets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    setup_library(&root);
    let stub = Stub::start(Mode::Worker);
    let remote = stub.worker_remote();
    let engine = engine(&root, &config);
    let library_id = engine.library_id().to_string();
    let catalog_library_id = stub.catalog_library_id(&library_id);
    let now = 1_800_000_000_000_i64;
    engine.sync_once(&remote, now).expect("首次同步");
    assert_published(&stub, &root, &catalog_library_id, now);
    let shas = catalog_shas(&root, &catalog_library_id, now);
    for sha in &shas {
        assert_eq!(stub.put_counts_for_sha(sha), 1);
    }

    // (a) 指纹不同但远端仍有 manifest：重置增量并重传全部 blob。
    let mut state = read_catalog_state(&engine);
    state["remote_fingerprint"] = Value::String("selfhost|http://127.0.0.1:1".into());
    write_catalog_state(&engine, &state);
    engine.sync_once(&remote, now + 1000).expect("指纹不符同步");
    assert_published(&stub, &root, &catalog_library_id, now + 1000);
    for sha in &shas {
        assert_eq!(stub.put_counts_for_sha(sha), 2, "指纹不符必须重传 {sha}");
    }
    let state = read_catalog_state(&engine);
    assert_ne!(state["remote_fingerprint"].as_str().unwrap(), "selfhost|http://127.0.0.1:1");

    // (b) 旧状态缺 remote_fingerprint（空）：同远端兼容接受，不重置、不重传。
    let mut legacy = read_catalog_state(&engine);
    legacy.as_object_mut().unwrap().remove("remote_fingerprint");
    write_catalog_state(&engine, &legacy);
    let puts_before = stub.total_object_puts();
    engine.sync_once(&remote, now + 2000).expect("旧状态兼容同步");
    assert_eq!(stub.total_object_puts(), puts_before, "缺指纹的旧状态不得触发重传");
    assert_published(&stub, &root, &catalog_library_id, now + 2000);
    assert!(
        !read_catalog_state(&engine)["remote_fingerprint"].as_str().unwrap().is_empty(),
        "兼容读取后应补写远端指纹"
    );

    // (c) 非法 sha 过滤；缺失的有效 sha 仅补齐该项。
    let mut filtered = read_catalog_state(&engine);
    let missing = shas[0].clone();
    let mut uploaded: Vec<Value> = shas
        .iter()
        .filter(|sha| **sha != missing)
        .map(|sha| Value::String(sha.clone()))
        .collect();
    uploaded.push(Value::String("not-a-sha256".into()));
    filtered["uploaded_blobs"] = Value::Array(uploaded);
    write_catalog_state(&engine, &filtered);
    let before_missing = stub.put_counts_for_sha(&missing);
    engine.sync_once(&remote, now + 3000).expect("过滤非法 sha 同步");
    assert_eq!(stub.put_counts_for_sha(&missing), before_missing + 1, "缺失项应补齐");
    let state = read_catalog_state(&engine);
    assert!(
        !state["uploaded_blobs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item.as_str() == Some("not-a-sha256")),
        "非法 sha 不得留在状态中"
    );

    // (d) v != 1 回退默认状态：视为无缓存，重传全部 blob。
    let mut wrong_version = read_catalog_state(&engine);
    wrong_version["v"] = Value::from(2);
    write_catalog_state(&engine, &wrong_version);
    let puts_before = stub.total_object_puts();
    engine.sync_once(&remote, now + 4000).expect("版本不符同步");
    assert_eq!(
        stub.total_object_puts() - puts_before,
        shas.len(),
        "版本不符回退默认后应重传全部预览/分片"
    );
    assert_published(&stub, &root, &catalog_library_id, now + 4000);
    assert_eq!(read_catalog_state(&engine)["v"], Value::from(1));
}

#[test]
fn catalog_publish_skips_when_library_route_missing_or_invalid() {
    // (a) 旧 Worker 无 GET /v1/library（404 not_found）→ 不 build、不上传、不写状态。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start_with(StubConfig {
            mode: Mode::Worker,
            catalog_supported: true,
            always_conflict_catalog_put: false,
            library_route_supported: false,
            server_library_id: "lib_worker_server_issued_01".to_string(),
        });
        let engine = engine(&root, &config);
        let now = 1_800_000_000_000_i64;
        let built = build_catalog(&root, "lib_worker_server_issued_01", now).unwrap();
        let outcome = engine
            .sync_once(&stub.worker_remote(), now)
            .expect("旧 Worker 无 /v1/library 不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        for sha in built.previews.keys() {
            assert_eq!(stub.put_counts_for_sha(sha), 0, "不得上传预览 {sha}");
        }
        for reference in &built.manifest.shards {
            assert_eq!(stub.put_counts_for_sha(&reference.sha256), 0, "不得上传分片");
        }
        assert_eq!(stub.catalog_put_calls(), 0, "不得尝试写 manifest");
        assert!(stub.catalog_bytes().is_none());
        assert!(
            !engine.paths().catalog_state_path().exists(),
            "未构建 catalog 时不得写出增量状态"
        );
    }

    // (b) /v1/library 返回非法 library_id → 仅跳过 catalog，主同步照常。
    {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let config = tmp.path().join("config");
        setup_library(&root);
        let stub = Stub::start_with(StubConfig {
            mode: Mode::Worker,
            catalog_supported: true,
            always_conflict_catalog_put: false,
            library_route_supported: true,
            server_library_id: "bad library id!".to_string(),
        });
        let engine = engine(&root, &config);
        let now = 1_800_000_000_000_i64;
        let built = build_catalog(&root, "lib_worker_server_issued_01", now).unwrap();
        let outcome = engine
            .sync_once(&stub.worker_remote(), now)
            .expect("非法库身份响应不得阻断主同步");
        assert_eq!(outcome.status, SyncOutcomeStatus::Uploaded { seq: 1 });
        for sha in built.previews.keys() {
            assert_eq!(stub.put_counts_for_sha(sha), 0, "不得上传预览 {sha}");
        }
        assert_eq!(stub.catalog_put_calls(), 0);
        assert!(stub.catalog_bytes().is_none());
        assert!(!engine.paths().catalog_state_path().exists());
    }

    // (c) 自部署指纹不含连接密钥。
    {
        let stub = Stub::start(Mode::Worker);
        let fp = stub.worker_remote().catalog_remote_fingerprint();
        assert!(fp.starts_with("selfhost|"));
        assert!(!fp.contains("qk_example_test_key"));
    }
}
