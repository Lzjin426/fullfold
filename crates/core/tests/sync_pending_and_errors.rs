//! 本机摘要、有限待上传清单（blocked 优先/标签脱敏）、超限隔离与错误分类回归。

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use fullfold_core::sync::LocalDirStorage;
use fullfold_core::{
    classify_cloud_sync_error, Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource,
    CloudSyncAction, CloudSyncErrorKind, CloudSyncPendingKind, CloudSyncPendingState, CoreError,
    Fullfold,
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
