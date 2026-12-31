//! 本机摘要、有限待上传清单（blocked 优先/标签脱敏）、超限隔离与错误分类回归。

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use fullfold_core::sync::{
    BoundedObject, ChangeBody, ConditionalPut, DeviceProgress, LibraryConfig, LocalDirStorage,
    PushReport, RemoteBatch, SyncChange, SyncStorage, VersionedBytes, SYNC_PROTOCOL,
};
use fullfold_core::{
    classify_cloud_sync_error, Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource,
    CloudSyncAction, CloudSyncErrorKind, CloudSyncPendingKind, CloudSyncPendingState,
    CloudSyncProvider, CloudSyncTarget, CoreError, Fullfold, Patch,
};

fn article_payload(markdown: &str, title: &str, url: &str) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<!doctype html><html><body><p>{markdown}</p></body></html>"),
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            quote_avatars: Vec::new(),
            require_all_images: false,
        }),
        tags: vec!["pending".to_string()],
        ..Default::default()
    }
}

fn create_article(lib: &Fullfold, title: &str, url: &str) -> String {
    lib.save_capture(&article_payload("# 标题\n\n正文", title, url), &mut |_| {})
        .unwrap()
        .items[0]
        .clone()
}

fn item_dir(lib: &Fullfold, id: &str) -> PathBuf {
    let doc = lib.article(&id.to_string()).unwrap();
    let mut dir = doc.markdown_path.parent().unwrap().to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir.parent().unwrap().to_path_buf();
    }
    dir
}

fn add_many_attachments(lib: &Fullfold, id: &str, count: usize) {
    let dir = item_dir(lib, id).join("files/bulk");
    fs::create_dir_all(&dir).unwrap();
    for index in 0..count {
        fs::write(dir.join(format!("p{index:04}.bin")), format!("bulk-{index:04}-payload")).unwrap();
    }
}

fn run_sync(lib: &Fullfold, remote: &LocalDirStorage) -> fullfold_core::CloudSyncSummary {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run_with_storage(remote, CloudSyncAction::SyncNow, &cancel, &mut |_| {})
        .unwrap()
}

#[test]
fn pending_list_prioritizes_blocked_and_reports_kinds_and_totals() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let lib = Fullfold::open(root.path().join("lib")).unwrap();
    // 正常条目 + 超附件单批预算条目。
    let normal = create_article(&lib, "正常条目", "https://example.test/normal");
    let oversized = create_article(&lib, "超限条目", "https://example.test/oversized");
    add_many_attachments(&lib, &oversized, 2049);
    lib.create_folder("项目", None).unwrap();
    lib.sync_enable().unwrap();
    assert_eq!(lib.sync_status().unwrap().pending_changes, 3);

    // 首次推送：正常条目与图库配置成功，超限条目保持隔离，不让整批失败。
    let summary = run_sync(&lib, &remote);
    assert_eq!(summary.blocked_changes, 1, "{summary:?}");
    let status = lib.sync_status().unwrap();
    assert_eq!(status.pending_changes, 1);
    assert_eq!(status.blocked_changes, 1);

    // 再加入一个普通待上传条目，验证 blocked 优先返回且 total/blocked 准确。
    let extra = create_article(&lib, "新增普通条目", "https://example.test/extra");
    let list_one = lib.cloud_sync_pending_items(1).unwrap();
    assert_eq!(list_one.total, 2);
    assert_eq!(list_one.blocked, 1);
    assert_eq!(list_one.entries.len(), 1);
    assert_eq!(list_one.entries[0].item_id, oversized);
    assert_eq!(list_one.entries[0].state, CloudSyncPendingState::Blocked);
    assert_eq!(list_one.entries[0].kind, CloudSyncPendingKind::Article);
    assert_eq!(list_one.entries[0].title, "超限条目");
    let reason = list_one.entries[0].reason.as_deref().unwrap();
    assert!(reason.contains("附件数量") || reason.contains("附件"), "{reason}");

    // limit=0 clamp 为至少 1。
    let list_zero = lib.cloud_sync_pending_items(0).unwrap();
    assert_eq!(list_zero.entries.len(), 1);
    assert_eq!(list_zero.entries[0].state, CloudSyncPendingState::Blocked);

    let list_all = lib.cloud_sync_pending_items(50).unwrap();
    assert_eq!(list_all.total, 2);
    assert_eq!(list_all.blocked, 1);
    assert_eq!(list_all.entries.len(), 2);
    assert_eq!(list_all.entries[0].state, CloudSyncPendingState::Blocked);
    assert_eq!(list_all.entries[1].state, CloudSyncPendingState::Pending);
    assert_eq!(list_all.entries[1].item_id, extra);
    assert_eq!(list_all.entries[1].kind, CloudSyncPendingKind::Article);
    assert_eq!(list_all.entries[1].title, "新增普通条目");
    assert!(list_all.entries[1].reason.is_none());
    // 标签不泄漏绝对路径。
    let root_text = root.path().to_string_lossy().to_string();
    for entry in &list_all.entries {
        assert!(!entry.title.contains(&root_text), "{entry:?}");
        assert!(!entry.item_id.contains('/'), "{entry:?}");
        if let Some(reason) = &entry.reason {
            assert!(!reason.contains(&root_text), "{entry:?}");
        }
    }
    // 原条目仍在本地可用。
    assert!(lib.item(&normal).is_ok());
    assert!(lib.item(&oversized).is_ok());
}

#[test]
fn pending_list_covers_library_purge_and_update_labels() {
    let root = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(root.path().join("lib")).unwrap();
    let keep = create_article(&lib, "保留条目", "https://example.test/keep");
    let gone = create_article(&lib, "将清空条目", "https://example.test/gone");
    lib.create_tag("clips", fullfold_core::ScopeFilter::Clips).unwrap();
    lib.sync_enable().unwrap();
    // 待发 Create / Update / Library 类型。
    assert_eq!(lib.cloud_sync_pending_items(50).unwrap().total, 3);
    lib.patch(
        &keep,
        &fullfold_core::Patch {
            note: Some("改备注".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    // 清空回收站生成 Purge 待发。
    lib.trash(std::slice::from_ref(&gone)).unwrap();
    lib.empty_trash().unwrap();
    let list = lib.cloud_sync_pending_items(50).unwrap();
    assert_eq!(list.total, 3, "{list:?}");
    assert!(list.entries.iter().any(|e| e.kind == CloudSyncPendingKind::Library && e.title.contains("图库")));
    assert!(list.entries.iter().any(|e| e.kind == CloudSyncPendingKind::Purge && e.title.contains("清空")));
    assert!(list.entries.iter().any(|e| e.kind == CloudSyncPendingKind::Article && e.item_id == keep));
    assert!(list.entries.iter().all(|e| e.state == CloudSyncPendingState::Pending));
}

#[test]
fn local_summary_counts_active_trashed_config_and_reports_scan_failure() {
    let root = tempfile::tempdir().unwrap();
    let root_dir = root.path().join("lib");
    let lib = Fullfold::open_named(&root_dir, Some("摘要库")).unwrap();
    let empty = lib.cloud_sync_local_summary().unwrap();
    assert_eq!((empty.active_items, empty.trashed_items, empty.has_config), (0, 0, false));

    let id = create_article(&lib, "条目", "https://example.test/summary");
    lib.create_folder("文件夹", None).unwrap();
    let summary = lib.cloud_sync_local_summary().unwrap();
    assert_eq!((summary.active_items, summary.trashed_items, summary.has_config), (1, 0, true));

    lib.trash(std::slice::from_ref(&id)).unwrap();
    let summary = lib.cloud_sync_local_summary().unwrap();
    assert_eq!((summary.active_items, summary.trashed_items), (0, 1));

    lib.restore(std::slice::from_ref(&id)).unwrap();
    let summary = lib.cloud_sync_local_summary().unwrap();
    assert_eq!((summary.active_items, summary.trashed_items), (1, 0));

    let bad_dir = root_dir.join("cap_broken_summary");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(bad_dir.join("item.json"), b"{broken").unwrap();
    let err = lib.cloud_sync_local_summary().unwrap_err();
    assert!(err.to_string().contains("无法读取"), "{err}");
    // 清理坏条目后恢复。
    fs::remove_dir_all(&bad_dir).unwrap();
    let summary = lib.cloud_sync_local_summary().unwrap();
    assert_eq!(summary.active_items, 1);
}

#[test]
fn classify_cloud_sync_error_covers_all_buckets() {
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timeout"
        ))),
        CloudSyncErrorKind::Offline
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "refused"
        ))),
        CloudSyncErrorKind::Offline
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(std::io::Error::other(
            "S3 网络请求失败：域名解析失败"
        ))),
        CloudSyncErrorKind::Offline
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(std::io::Error::other(
            "WebDAV 读取网络失败：连接中断"
        ))),
        CloudSyncErrorKind::Offline
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "WebDAV 请求被限流或服务暂不可用（HTTP 429）"
        ))),
        CloudSyncErrorKind::RateLimited
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::StorageFull,
            "disk full"
        ))),
        CloudSyncErrorKind::SpaceFull
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(std::io::Error::other(
            "S3 存储配额不足"
        ))),
        CloudSyncErrorKind::SpaceFull
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Unsupported(
            "WebDAV 读取认证失败（HTTP 401）".to_string()
        )),
        CloudSyncErrorKind::NeedsAuth
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Io(
            std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "WebDAV 读取权限不足（HTTP 403）"
            )
        )),
        CloudSyncErrorKind::PermissionDenied
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Unsupported(
            "单条待发变更 cap_x 的附件数量 2049 > 2048，已隔离待单独重试".to_string()
        )),
        CloudSyncErrorKind::Blocked
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Unsupported(
            "批次附件总字节超过上限：附件总字节 300 > 268435456".to_string()
        )),
        CloudSyncErrorKind::Blocked
    );
    assert_eq!(
        classify_cloud_sync_error(&CoreError::Corrupt("损坏".to_string())),
        CloudSyncErrorKind::Unknown
    );
}


struct RejectBatchPublish<'a> {
    inner: &'a LocalDirStorage,
    status: u16,
}

impl SyncStorage for RejectBatchPublish<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        if key.starts_with("batches/") {
            return Err(CoreError::Io(std::io::Error::other(format!(
                "模拟远端写入失败 HTTP {}",
                self.status
            ))));
        }
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn get_with_version(
        &self,
        key: &str,
    ) -> fullfold_core::Result<Option<VersionedBytes>> {
        self.inner.get_with_version(key)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

fn probe_target() -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: "http://127.0.0.1:9".to_string(),
        bucket: "example-bucket".to_string(),
        region: "auto".to_string(),
        prefix: "sync".to_string(),
        path_style: Some(true),
        username: "example-access".to_string(),
        secret: "example-secret".to_string(),
        session_token: None,
    }
}

#[test]
fn inflight_failed_upload_is_visible_to_app_status_pending_list_and_probe() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let lib = Fullfold::open_with_sync_install_id(root.path().join("lib"), "install-inflight-app").unwrap();
    let id1 = create_article(&lib, "条目一", "https://example.test/inflight-one");
    let id2 = create_article(&lib, "条目二", "https://example.test/inflight-two");
    lib.sync_enable().unwrap();
    assert_eq!(lib.sync_push(&remote).unwrap().changes, 2);
    let next_seq = lib.sync_status().unwrap().next_batch_seq;
    assert_eq!(next_seq, 2);
    let target = probe_target();
    let cancel = Arc::new(AtomicBool::new(false));

    for (round, status) in [403u16, 507, 500].into_iter().enumerate() {
        let title1 = format!("失败{status}-甲");
        let title2 = format!("失败{status}-乙");
        lib.patch(
            &id1,
            &Patch {
                title: Some(title1.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        lib.patch(
            &id2,
            &Patch {
                title: Some(title2.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let failing = RejectBatchPublish {
            inner: &remote,
            status,
        };
        let err = lib.sync_push(&failing).unwrap_err();
        assert!(err.to_string().contains(&format!("HTTP {status}")), "{err}");

        // 内部状态语义保持不变：仅统计 pending 表，inflight 仅以 inflight_seq 暴露。
        let internal = lib.sync_status().unwrap();
        assert_eq!(internal.inflight_seq, Some(next_seq + round as u64));
        assert_eq!(internal.pending_changes, 0);
        assert_eq!(internal.blocked_changes, 0);

        // app 面向状态与清单必须看到 inflight 批次中的 2 条未上传变更。
        let app = lib.cloud_sync_status().unwrap();
        assert_eq!(app.pending_changes, 2);
        assert_eq!(app.blocked_changes, 0);
        assert_eq!(app.inflight_seq, internal.inflight_seq);
        let list = lib.cloud_sync_pending_items(50).unwrap();
        assert_eq!(list.total, 2);
        assert_eq!(list.blocked, 0);
        assert_eq!(list.entries.len(), 2);
        assert!(list
            .entries
            .iter()
            .all(|entry| entry.state == CloudSyncPendingState::Pending
                && entry.kind == CloudSyncPendingKind::Article
                && entry.reason.is_none()));
        assert!(list
            .entries
            .iter()
            .any(|entry| entry.item_id == id1 && entry.title == title1));
        assert!(list
            .entries
            .iter()
            .any(|entry| entry.item_id == id2 && entry.title == title2));
        let limited = lib.cloud_sync_pending_items(1).unwrap();
        assert_eq!(limited.total, 2);
        assert_eq!(limited.entries.len(), 1);
        assert_eq!(limited.entries[0].state, CloudSyncPendingState::Pending);

        // 存在 inflight 时本地即可判定待上传，不应访问远端（目标端口故意不可达）。
        assert!(lib.cloud_sync_probe(&target, &cancel).unwrap());

        // 远端恢复后 SyncNow 续传成功，内部与 app 状态都清零。
        let summary = run_sync(&lib, &remote);
        assert_eq!(summary.status.pending_changes, 0);
        assert_eq!(summary.status.inflight_seq, None);
        let internal = lib.sync_status().unwrap();
        assert_eq!(internal.pending_changes, 0);
        assert_eq!(internal.inflight_seq, None);
        let app = lib.cloud_sync_status().unwrap();
        assert_eq!(app.pending_changes, 0);
        assert_eq!(app.inflight_seq, None);
        let after = lib.cloud_sync_pending_items(50).unwrap();
        assert_eq!(after.total, 0);
        assert!(after.entries.is_empty());
    }

    // 失败后同一条目又产生新 pending 编辑：inflight 与 pending 相加不漏报；清单都覆盖且总数一致。
    lib.patch(
        &id1,
        &Patch {
            title: Some("批次中旧标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    lib.patch(
        &id2,
        &Patch {
            title: Some("批次中另一标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let failing = RejectBatchPublish {
        inner: &remote,
        status: 500,
    };
    assert!(lib.sync_push(&failing).is_err());
    lib.patch(
        &id1,
        &Patch {
            title: Some("失败后再次编辑".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let internal = lib.sync_status().unwrap();
    assert_eq!(internal.pending_changes, 1);
    assert!(internal.inflight_seq.is_some());
    let app = lib.cloud_sync_status().unwrap();
    assert_eq!(app.pending_changes, 3, "1 条新 pending + 2 条 inflight");
    let list = lib.cloud_sync_pending_items(50).unwrap();
    assert_eq!(list.total, 3);
    assert_eq!(list.entries.len(), 3);
    assert_eq!(
        list.entries.iter().filter(|entry| entry.item_id == id1).count(),
        2
    );
    assert_eq!(
        list.entries.iter().filter(|entry| entry.item_id == id2).count(),
        1
    );
    assert!(list
        .entries
        .iter()
        .any(|entry| entry.item_id == id1 && entry.title == "失败后再次编辑"));
    let limited = lib.cloud_sync_pending_items(2).unwrap();
    assert_eq!(limited.total, 3);
    assert_eq!(limited.entries.len(), 2);

    run_sync(&lib, &remote);
    assert_eq!(lib.cloud_sync_status().unwrap().pending_changes, 0);
    assert_eq!(lib.cloud_sync_status().unwrap().inflight_seq, None);
    assert_eq!(lib.item(&id1).unwrap().title, "失败后再次编辑");
}

#[test]
fn unsorted_library_tags_converge_without_repeated_library_batches() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let lib_root = root.path().join("lib");
    let lib = Fullfold::open_with_sync_install_id(&lib_root, "install-tag-sort").unwrap();
    let _ = create_article(&lib, "标签排序", "https://example.test/tag-order");
    drop(lib);
    // 合成夹具：library.json 中标签未排序（旧库/测试夹具可能缺规范化）。
    let library_path = lib_root.join(".fullfold/library.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&library_path).unwrap()).unwrap();
    value["clip_tags"] = serde_json::json!(["zeta", "alpha", "meta"]);
    value["gallery_tags"] = serde_json::json!(["y", "x"]);
    fs::write(&library_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    let lib = Fullfold::open_with_sync_install_id(&lib_root, "install-tag-sort").unwrap();
    lib.sync_enable().unwrap();
    let first = lib.sync_push(&remote).unwrap();
    assert_eq!(first.seq, Some(1));
    assert!(first.changes >= 2, "应包含条目与一次标签配置: {first:?}");
    let device_id = lib.sync_status().unwrap().device_id.unwrap();
    let progress: serde_json::Value = serde_json::from_slice(
        &remote
            .get(&format!("devices/{device_id}/progress.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let seq = progress["latest_seq"].as_u64().unwrap();
    let batch: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!("batches/{device_id}/{seq}.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let config = batch
        .changes
        .iter()
        .find_map(|change| match &change.body {
            ChangeBody::Library { config } => Some(config),
            _ => None,
        })
        .expect("配置变更");
    assert_eq!(config.clip_tags, vec!["alpha", "meta", "zeta"]);
    assert_eq!(config.gallery_tags, vec!["x", "y"]);
    assert_eq!(lib.sync_status().unwrap().pending_changes, 0);
    assert_eq!(lib.cloud_sync_status().unwrap().pending_changes, 0);
    assert_eq!(lib.sync_push(&remote).unwrap(), PushReport::default());
    assert_eq!(remote.list("batches/").unwrap().len(), 1);

    // 之后再发生一次普通配置变更也只形成一个配置批次，不会因磁盘标签仍未排序而反复回声。
    lib.create_folder("项目", None).unwrap();
    let second = lib.sync_push(&remote).unwrap();
    assert_eq!(second.seq, Some(2));
    assert_eq!(second.changes, 1, "只有文件夹配置变更");
    assert_eq!(lib.sync_status().unwrap().pending_changes, 0);
    assert_eq!(lib.sync_push(&remote).unwrap(), PushReport::default());
    assert_eq!(remote.list("batches/").unwrap().len(), 2);
}

#[test]
fn legacy_unsorted_remote_library_config_applies_without_pending_echo() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library_id = "lib_legacy_unsorted";
    remote
        .put(
            "library.json",
            &serde_json::to_vec(&serde_json::json!({
                "protocol": SYNC_PROTOCOL,
                "library_id": library_id,
            }))
            .unwrap(),
        )
        .unwrap();
    let batch = RemoteBatch {
        protocol: SYNC_PROTOCOL,
        library_id: library_id.to_string(),
        device_id: "dev_legacy".to_string(),
        seq: 1,
        changes: vec![SyncChange {
            change_id: "dev_legacy-1".to_string(),
            item_id: "__library__".to_string(),
            device_version: 1,
            body: ChangeBody::Library {
                config: LibraryConfig {
                    folders: Vec::new(),
                    deleted_folders: Vec::new(),
                    clip_tags: vec!["zeta".to_string(), "alpha".to_string()],
                    gallery_tags: vec!["beta".to_string(), "alpha".to_string()],
                    tag_styles: serde_json::json!({}),
                    tag_base: None,
                },
            },
        }],
    };
    remote
        .put(
            "batches/dev_legacy/1.json",
            &serde_json::to_vec(&batch).unwrap(),
        )
        .unwrap();
    remote
        .put(
            "devices/dev_legacy/progress.json",
            &serde_json::to_vec(&DeviceProgress {
                protocol: SYNC_PROTOCOL,
                library_id: library_id.to_string(),
                device_id: "dev_legacy".to_string(),
                latest_seq: 1,
            })
            .unwrap(),
        )
        .unwrap();

    let lib_root = root.path().join("lib");
    let lib = Fullfold::open_with_sync_install_id(&lib_root, "install-tag-legacy").unwrap();
    lib.sync_join(&remote).unwrap();
    lib.sync_pull(&remote).unwrap();
    let library_json: serde_json::Value =
        serde_json::from_slice(&fs::read(lib_root.join(".fullfold/library.json")).unwrap()).unwrap();
    assert_eq!(
        library_json["clip_tags"],
        serde_json::json!(["alpha", "zeta"])
    );
    assert_eq!(
        library_json["gallery_tags"],
        serde_json::json!(["alpha", "beta"])
    );
    assert_eq!(lib.sync_status().unwrap().pending_changes, 0);
    assert_eq!(lib.cloud_sync_status().unwrap().pending_changes, 0);
    assert_eq!(lib.cloud_sync_pending_items(50).unwrap().total, 0);
    assert_eq!(lib.sync_push(&remote).unwrap(), PushReport::default());
    assert_eq!(remote.list("batches/").unwrap(), vec!["batches/dev_legacy/1.json"]);
}
