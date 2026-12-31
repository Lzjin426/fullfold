//! 首次加入隔离回归：同名非空库分开、新空位置下载、同身份续接与重连幂等。

use std::path::Path;
use std::sync::atomic::AtomicBool;

use fullfold_core::sync::{LocalDirStorage, SyncStorage};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, CloudSyncAction, Filter,
    Fullfold, Patch, Sort,
};

fn article_payload(markdown: &str, title: &str) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/first-join".to_string(),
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
            ..Default::default()
        }),
        tags: vec!["first-join".to_string()],
        note: "join".to_string(),
        ..Default::default()
    }
}

fn run_action(lib: &Fullfold, remote: &LocalDirStorage, action: CloudSyncAction) -> Result<(), String> {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run_with_storage(remote, action, &cancel, &mut |_| {})
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn article_md(lib: &Fullfold, id: &str) -> String {
    let doc = lib.article(&id.to_string()).unwrap();
    std::fs::read_to_string(doc.markdown_path).unwrap()
}

fn remote_keys(remote: &LocalDirStorage) -> Vec<String> {
    let mut keys = remote.list("").unwrap();
    keys.sort();
    keys
}

fn create_remote_library(root: &Path) -> (Fullfold, LocalDirStorage, String, String) {
    let lib_a = root.join("lib_a");
    let remote = LocalDirStorage::new(root.join("remote"));
    let a = Fullfold::open_named(&lib_a, Some("同名资料库")).unwrap();
    a.sync_enable().unwrap();
    let saved = a
        .save_capture(&article_payload("# 远端原稿\n\n这是甲图库的正文。", "甲文章"), &mut |_| {})
        .unwrap();
    let item_id = saved.items[0].clone();
    run_action(&a, &remote, CloudSyncAction::SyncNow).unwrap();
    let library_id = a.info().id.clone();
    (a, remote, item_id, library_id)
}

#[test]
fn same_name_nonempty_libraries_stay_separate_and_new_empty_location_downloads_confirmed_remote() {
    let root = tempfile::tempdir().unwrap();
    let (a, remote, remote_item, remote_library_id) = create_remote_library(root.path());
    assert_eq!(a.info().name, "同名资料库");
    let remote_before = remote_keys(&remote);
    let header_before = remote.get("library.json").unwrap().unwrap();

    // 乙：无关的同名非空图库，加入必须本地拒绝，身份、内容与远端都不变。
    let lib_b = root.path().join("lib_b");
    let b = Fullfold::open_named(&lib_b, Some("同名资料库")).unwrap();
    assert_ne!(b.info().id, remote_library_id);
    let b_item = b
        .save_capture(&article_payload("# 乙自己的正文\n\n不能被远端覆盖。", "乙文章"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let b_id = b.info().id.clone();
    let err = run_action(&b, &remote, CloudSyncAction::Join).unwrap_err();
    assert!(err.contains("空图库"), "{err}");
    assert_eq!(b.info().id, b_id, "加入被拒后不得改写本地图库身份");
    assert!(!b.sync_status().unwrap().enabled);
    assert_eq!(
        article_md(&b, &b_item),
        "# 乙自己的正文\n\n不能被远端覆盖。"
    );
    assert!(b.item(&remote_item).is_err());
    assert_eq!(remote_keys(&remote), remote_before, "拒绝加入不得写远端");
    assert_eq!(
        remote.get("library.json").unwrap().unwrap(),
        header_before,
        "远端库头不得变化"
    );

    // 丙：在另一处新建的空库，经既有加入入口下载已确认的远端图库。
    let lib_c = root.path().join("new_empty_location");
    let c = Fullfold::open_named(&lib_c, Some("同名资料库")).unwrap();
    assert_ne!(c.info().id, remote_library_id);
    run_action(&c, &remote, CloudSyncAction::Join).unwrap();
    assert_eq!(c.info().id, remote_library_id, "空库加入后采用远端身份");
    assert_eq!(c.info().name, "同名资料库");
    assert!(c.sync_status().unwrap().enabled);
    assert!(c.item(&remote_item).is_ok());
    assert_eq!(
        article_md(&c, &remote_item),
        "# 远端原稿\n\n这是甲图库的正文。"
    );
    assert!(c.item(&b_item).is_err(), "丙只下远端图库，不混入乙的条目");
    assert_eq!(
        article_md(&b, &b_item),
        "# 乙自己的正文\n\n不能被远端覆盖。",
        "原图库保持不变"
    );
    assert_eq!(
        remote.get("library.json").unwrap().unwrap(),
        header_before,
        "首次加入不改写远端库头"
    );

    // 重连幂等：再次加入同一远端不换身份、不重置设备、不重复写批次或库头。
    let after_first_join = remote_keys(&remote);
    let status_first = c.sync_status().unwrap();
    let device_first = status_first.device_id.clone();
    run_action(&c, &remote, CloudSyncAction::Join).unwrap();
    let status_second = c.sync_status().unwrap();
    assert_eq!(status_second.library_id, status_first.library_id);
    assert_eq!(status_second.device_id, device_first);
    assert_eq!(status_second.next_batch_seq, status_first.next_batch_seq);
    assert_eq!(remote_keys(&remote), after_first_join, "重连不得新增远端键");
    assert_eq!(c.info().id, remote_library_id);
    assert_eq!(
        article_md(&c, &remote_item),
        "# 远端原稿\n\n这是甲图库的正文。"
    );
    let count_c = c
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap()
        .total;
    assert_eq!(count_c, 1, "重连不得重复产生条目");

    // 同身份才续接：重连到另一图库身份（同名不同 ID）的远端时必须明确拒绝。
    let other_lib = root.path().join("lib_other");
    let other_remote = LocalDirStorage::new(root.path().join("remote_other"));
    let other = Fullfold::open_named(&other_lib, Some("同名资料库")).unwrap();
    other.sync_enable().unwrap();
    let _ = other
        .save_capture(&article_payload("# 另一图库\n\n不同身份。", "另一文章"), &mut |_| {})
        .unwrap();
    run_action(&other, &other_remote, CloudSyncAction::SyncNow).unwrap();
    let c_before = article_md(&c, &remote_item);
    let err = run_action(&c, &other_remote, CloudSyncAction::SyncNow).unwrap_err();
    assert!(
        err.contains("身份") || err.contains("图库 ID") || err.contains("不一致"),
        "错误应说明身份不一致: {err}"
    );
    assert_eq!(c.info().id, remote_library_id);
    assert_eq!(article_md(&c, &remote_item), c_before);
    assert!(c.item(&b_item).is_err());
}

#[test]
fn local_pending_edit_survives_failed_reconnect_to_wrong_identity_remote() {
    let root = tempfile::tempdir().unwrap();
    let (_a, remote, item_id, library_id) = create_remote_library(root.path());
    let lib_c = root.path().join("lib_c");
    let c = Fullfold::open_named(&lib_c, Some("同名资料库")).unwrap();
    run_action(&c, &remote, CloudSyncAction::Join).unwrap();
    assert_eq!(c.info().id, library_id);

    // 丙离线改标题，随后误连到另一个同名但身份不同的远端；本地修改与待发状态必须保留。
    c.patch(
        &item_id,
        &Patch {
            title: Some("丙的离线标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let wrong_remote = LocalDirStorage::new(root.path().join("remote_wrong"));
    let wrong = Fullfold::open_named(root.path().join("lib_wrong"), Some("同名资料库")).unwrap();
    wrong.sync_enable().unwrap();
    let _ = wrong
        .save_capture(&article_payload("# 其他图库\n\n不同身份。", "其他"), &mut |_| {})
        .unwrap();
    run_action(&wrong, &wrong_remote, CloudSyncAction::SyncNow).unwrap();
    let before = c.sync_status().unwrap();
    assert_eq!(before.pending_changes, 1);
    let err = run_action(&c, &wrong_remote, CloudSyncAction::SyncNow).unwrap_err();
    assert!(err.contains("身份") || err.contains("不一致"), "{err}");
    assert_eq!(c.info().id, library_id);
    assert_eq!(c.item(&item_id).unwrap().title, "丙的离线标题");
    assert_eq!(c.sync_status().unwrap().pending_changes, 1);

    // 连回正确身份远端后仍能推送这条离线修改。
    run_action(&c, &remote, CloudSyncAction::SyncNow).unwrap();
    assert_eq!(c.sync_status().unwrap().pending_changes, 0);
    let a = Fullfold::open(root.path().join("lib_a")).unwrap();
    run_action(&a, &remote, CloudSyncAction::SyncNow).unwrap();
    assert_eq!(a.item(&item_id).unwrap().title, "丙的离线标题");
}
