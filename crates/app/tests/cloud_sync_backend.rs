//! T5 云同步后端/独立后台线程定向集成回归（本机回环 WebDAV 模拟，不访问真实云或真实图库）。

#![cfg(not(target_family = "wasm"))]

mod cloud_dav_mock;

use std::sync::atomic::AtomicBool;

use cloud_dav_mock::MockDav;
use fullfold_core::recapture::RecaptureChoice;
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    CloudSyncAction, CloudSyncConflictKind, CloudSyncProvider, CloudSyncStatus, CloudSyncTarget,
    Fullfold, ImportSource,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn png_bytes_seed(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(4, 4);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 30),
            seed.wrapping_add(y as u8 * 30),
            160,
            255,
        ]);
    }
    let mut buffer = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn png_bytes() -> Vec<u8> {
    png_bytes_seed(0)
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn article_payload(markdown: &str, seed: u8, title: &str) -> CapturePayload {
    let inline_png = png_bytes_seed(seed);
    let cover_png = png_bytes_seed(seed.wrapping_add(1));
    let html = format!("<!doctype html><html><body><p>{markdown}</p></body></html>");
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/conflict-article".to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", base64_encode(&inline_png))),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", base64_encode(&cover_png))),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html,
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            quote_avatars: Vec::new(),
            require_all_images: false,
        }),
        tags: vec!["sync".to_string()],
        note: "conflict".to_string(),
        ..Default::default()
    }
}

fn webdav_target(url: &str, user: &str, pass: &str) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: url.to_string(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: String::new(),
        path_style: None,
        username: user.to_string(),
        secret: pass.to_string(),
        session_token: None,
    }
}

fn open_lib(root: &std::path::Path, install: &str) -> Fullfold {
    Fullfold::open_with_sync_install_id(root, install).unwrap()
}

fn import_one(lib: &Fullfold, name: &str) -> String {
    lib.import(
        vec![ImportSource::Bytes {
            bytes: png_bytes(),
            filename: name.to_string(),
        }],
        &mut |_| {},
    )
    .unwrap()
    .imported_ids[0]
        .clone()
}

fn run_action(
    lib: &Fullfold,
    target: &CloudSyncTarget,
    action: CloudSyncAction,
) -> fullfold_core::Result<fullfold_core::CloudSyncSummary> {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run(target, action, &cancel, &mut |_| {})
}

#[test]
fn readonly_test_connection_wrong_library_and_nonempty_join_are_safe() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let lib_a = open_lib(&root_a, "install-a");
    let _item = import_one(&lib_a, "photo.png");
    drop(lib_a);

    let server = MockDav::start();
    let target = webdav_target(&server.base_url(), "alice", "secret-value");
    let debug = format!("{target:?}");
    assert!(!debug.contains("alice") && !debug.contains("secret-value"));

    // 只读图库：状态安全默认、拒绝测试/执行/冲突修改、不联网、不生成同步状态。
    let readonly = Fullfold::open_read_only(&root_a).unwrap();
    assert_eq!(
        readonly.cloud_sync_status().unwrap(),
        CloudSyncStatus::default()
    );
    let err = readonly.cloud_sync_test(&target).unwrap_err().to_string();
    assert!(err.contains("只读"), "{err}");
    let err = run_action(&readonly, &target, CloudSyncAction::Create)
        .unwrap_err()
        .to_string();
    assert!(err.contains("只读"), "{err}");
    assert!(server.requests().is_empty());
    assert!(readonly.cloud_sync_conflicts().unwrap().is_empty());
    assert!(readonly.cloud_sync_resolve_title(&_item, "x").is_err());
    assert!(!root_a.join(".fullfold/sync/state.db").exists());

    // 可写图库：只读连接测试不写远端，也不启用本地同步或自动同步。
    let lib_a = open_lib(&root_a, "install-a");
    lib_a.cloud_sync_test(&target).unwrap();
    let requests = server.requests();
    assert!(
        requests.iter().all(|(method, _)| method == "PROPFIND"),
        "{requests:?}"
    );
    assert!(!requests.is_empty());
    assert!(!lib_a.cloud_sync_status().unwrap().enabled);
    assert!(!root_a.join(".fullfold/sync/state.db").exists());

    // 错库：远端库头属于其他图库时拒绝，不写远端、不创建本地同步状态。
    server.insert_raw(
        "library.json",
        br#"{"protocol":2,"library_id":"lib_other"}"#,
    );
    let before = server.requests().len();
    let err = run_action(&lib_a, &target, CloudSyncAction::Create)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("已有云端图库") || err.contains("更换独立目录") || err.contains("其他图库"),
        "{err}"
    );
    let after = server.requests();
    assert!(
        after[before..].iter().all(|(method, path)| {
            method == "GET"
                && (path == "/dav/library.json" || path == "/dav/catalog/manifest.json")
        }),
        "unexpected remote requests: {:?}",
        &after[before..]
    );
    assert_eq!(
        server.get_raw("library.json").as_deref(),
        Some(&br#"{"protocol":2,"library_id":"lib_other"}"#[..])
    );
    assert!(!lib_a.cloud_sync_status().unwrap().enabled);
    assert!(!root_a.join(".fullfold/sync/state.db").exists());

    // 非空图库不能加入已有云端图库：本地直接拒绝，不发送任何请求。
    let before = server.requests().len();
    let err = run_action(&lib_a, &target, CloudSyncAction::Join)
        .unwrap_err()
        .to_string();
    assert!(err.contains("空图库"), "{err}");
    assert_eq!(server.requests().len(), before);

    // 空图库加入时，远端协议过旧/损坏库头明确拒绝且不写入。
    let root_b = tmp.path().join("lib_b");
    let empty = open_lib(&root_b, "install-b");
    server.insert_raw("library.json", br#"{"protocol":99,"library_id":"lib_x"}"#);
    let before = server.requests().len();
    let err = run_action(&empty, &target, CloudSyncAction::Join)
        .unwrap_err()
        .to_string();
    assert!(err.contains("协议") || err.contains("不支持"), "{err}");
    assert_eq!(
        &server.requests()[before..],
        &[("GET".to_string(), "/dav/library.json".to_string())]
    );
    assert!(!empty.cloud_sync_status().unwrap().enabled);
    assert!(!root_b.join(".fullfold/sync/state.db").exists());
}

#[test]
fn empty_cloud_library_can_be_joined_immediately_after_create() {
    let tmp = tempfile::tempdir().unwrap();
    let server = MockDav::start();
    let target = webdav_target(&server.base_url(), "alice", "secret-value");
    let creator = open_lib(&tmp.path().join("creator"), "install-empty-creator");
    let joiner = open_lib(&tmp.path().join("joiner"), "install-empty-joiner");

    let created = run_action(&creator, &target, CloudSyncAction::Create).unwrap();
    assert!(created.status.enabled);
    assert_eq!(created.pushed_changes, 0);
    let joined = run_action(&joiner, &target, CloudSyncAction::Join).unwrap();
    assert_eq!(joined.items_created, 0);
    assert_eq!(joiner.info().id, creator.info().id);

    // 已有云端图库的目录再次新建必须拒绝并提示更换独立目录，绝不覆盖库头。
    let err = run_action(&creator, &target, CloudSyncAction::Create)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("已有云端图库") || err.contains("更换独立目录"),
        "{err}"
    );
    let header_writes = server.requests().into_iter().filter(|(method, path)| {
        method == "PUT" && path == "/dav/library.json"
    }).count();
    assert_eq!(header_writes, 1);
    let header: serde_json::Value =
        serde_json::from_slice(&server.get_raw("library.json").unwrap()).unwrap();
    assert_eq!(header["protocol"], 2, "新建云库默认使用协议 v2");
}

#[test]
fn backend_create_join_roundtrip_conflict_origins_and_app_flows_are_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let server = MockDav::start();
    let target = webdav_target(&server.base_url(), "alice", "secret-value");

    let lib_a = open_lib(&tmp.path().join("lib_a"), "install-a");
    let item_a = import_one(&lib_a, "photo.png");
    lib_a.cloud_sync_test(&target).unwrap();
    assert!(
        server
            .requests()
            .iter()
            .all(|(method, _)| method == "PROPFIND")
    );

    let mut progress = Vec::new();
    let cancel = AtomicBool::new(false);
    let created = lib_a
        .cloud_sync_run(&target, CloudSyncAction::Create, &cancel, &mut |step| {
            progress.push(step)
        })
        .unwrap();
    assert!(created.status.enabled);
    assert!(created.pushed_changes >= 1);
    assert!(progress.contains(&fullfold_core::CloudSyncProgress::Connecting));
    assert!(progress.contains(&fullfold_core::CloudSyncProgress::Pulling));
    use fullfold_core::{CloudSyncProgress, CloudSyncPushPhase};
    assert!(progress.contains(&CloudSyncProgress::PreparingPush { batch: 1 }));
    assert!(progress.iter().any(|step| matches!(
        step,
        CloudSyncProgress::Pushing(push)
            if push.phase == CloudSyncPushPhase::Attachments
                && push.attachments_ready == 1
                && push.attachment_bytes_uploaded == png_bytes().len() as u64
    )));
    assert!(progress.iter().any(|step| matches!(
        step,
        CloudSyncProgress::Pushing(push)
            if push.phase == CloudSyncPushPhase::Complete && push.run_items_committed == 1
    )));
    assert_eq!(progress.last(), Some(&CloudSyncProgress::CheckingStatus));
    let header: serde_json::Value =
        serde_json::from_slice(&server.get_raw("library.json").unwrap()).unwrap();
    assert_eq!(header["library_id"], lib_a.info().id);

    let lib_b = open_lib(&tmp.path().join("lib_b"), "install-b");
    let joined = run_action(&lib_b, &target, CloudSyncAction::Join).unwrap();
    assert!(joined.items_created >= 1);
    assert_eq!(lib_b.info().id, lib_a.info().id);
    assert_eq!(lib_b.item(&item_a).unwrap().title, "photo");

    // 并发标题冲突：双方各自离线改标题，拉取后生成冲突原稿，查看并采用一份，再同步收敛。
    lib_a
        .patch(
            &item_a,
            &fullfold_core::Patch {
                title: Some("A 标题".into()),
                ..Default::default()
            },
        )
        .unwrap();
    lib_b
        .patch(
            &item_a,
            &fullfold_core::Patch {
                title: Some("B 标题".into()),
                ..Default::default()
            },
        )
        .unwrap();
    run_action(&lib_a, &target, CloudSyncAction::SyncNow).unwrap();
    run_action(&lib_b, &target, CloudSyncAction::SyncNow).unwrap();
    let conflicts = lib_b.cloud_sync_conflicts().unwrap();
    let title_conflict = conflicts
        .iter()
        .find(|conflict| conflict.kind == CloudSyncConflictKind::Title)
        .expect("应发现标题冲突原稿");
    assert!(
        title_conflict
            .original_titles
            .iter()
            .any(|title| title == "A 标题")
    );
    assert!(
        title_conflict
            .original_titles
            .iter()
            .any(|title| title == "B 标题")
    );
    let rejected = lib_b
        .cloud_sync_resolve_title(&item_a, "不是原稿")
        .unwrap_err()
        .to_string();
    assert!(rejected.contains("原稿"), "{rejected}");
    let chosen = title_conflict.original_titles[0].clone();
    let resolved = lib_b.cloud_sync_resolve_title(&item_a, &chosen).unwrap();
    assert_eq!(resolved.title, chosen);
    let after = lib_b.cloud_sync_conflicts().unwrap();
    assert!(
        !after
            .iter()
            .any(|conflict| conflict.id == title_conflict.id)
    );

    run_action(&lib_b, &target, CloudSyncAction::SyncNow).unwrap();
    run_action(&lib_a, &target, CloudSyncAction::SyncNow).unwrap();
    assert_eq!(lib_a.item(&item_a).unwrap().title, chosen);

    // 真实附件冲突：A/B 分别离线重抓同一篇文章的不同配图与正文，同步后应发现冲突副本。
    let article_initial = article_payload("# 附件冲突\n\n初始正文。", 20, "附件冲突");
    let article_id = lib_a
        .save_capture(&article_initial, &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    run_action(&lib_a, &target, CloudSyncAction::SyncNow).unwrap();
    run_action(&lib_b, &target, CloudSyncAction::SyncNow).unwrap();
    assert!(lib_b.item(&article_id).is_ok());
    let draft_a = article_payload("# 附件冲突\n\nA 离线稿。", 21, "附件冲突");
    let draft_b = article_payload("# 附件冲突\n\nB 离线稿。", 22, "附件冲突");
    lib_a
        .apply_article_recapture(&article_id, &draft_a, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    lib_b
        .apply_article_recapture(&article_id, &draft_b, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    run_action(&lib_a, &target, CloudSyncAction::SyncNow).unwrap();
    run_action(&lib_b, &target, CloudSyncAction::SyncNow).unwrap();
    let article_dir = lib_b
        .article(&article_id)
        .unwrap()
        .markdown_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let conflicts = lib_b.cloud_sync_conflicts().unwrap();
    let attachments: Vec<_> = conflicts
        .iter()
        .filter(|conflict| {
            conflict.kind == CloudSyncConflictKind::Attachment
                && conflict.item_id == article_id
        })
        .collect();
    assert!(
        !attachments.is_empty(),
        "真实双库离线改稿后应发现附件冲突副本"
    );
    let mut retained_text = std::fs::read_to_string(
        lib_b.article(&article_id).unwrap().markdown_path,
    )
    .unwrap();
    for attachment in &attachments {
        let relative = attachment.relative_path.as_deref().unwrap();
        assert!(relative.contains("conflict-"), "{relative}");
        let file_path = attachment.file_path.as_deref().unwrap();
        assert!(
            file_path.starts_with(&article_dir),
            "冲突文件路径必须受条目目录限制：{}",
            file_path.display()
        );
        let file_bytes = std::fs::read(file_path).unwrap();
        assert_eq!(attachment.bytes, file_bytes.len() as u64);
        if let Ok(text) = String::from_utf8(file_bytes) {
            retained_text.push_str(&text);
        }
    }
    assert!(
        retained_text.contains("A 离线稿。") && retained_text.contains("B 离线稿。"),
        "真实双库离线改稿的正文与冲突副本都应保留"
    );

    // 取消令牌生效：预置取消后不进行任何云端写入。
    let before = server.requests().len();
    let canceled = AtomicBool::new(true);
    let err = lib_a
        .cloud_sync_run(&target, CloudSyncAction::SyncNow, &canceled, &mut |_| {})
        .unwrap_err();
    assert!(matches!(err, fullfold_core::CoreError::Canceled));
    assert_eq!(server.requests().len(), before);
}
