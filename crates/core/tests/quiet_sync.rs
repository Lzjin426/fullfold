//! Quiet 双向同步的数据面：关联指针、版本快照、待推队列与旧库兼容。

use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    Highlight, ItemId, Patch, QuietDoc, QuietPendingComment,
};

fn temp_root(tag: &str) -> std::path::PathBuf {
    let base = std::env::temp_dir().join(format!(
        "fullfold_quiet_sync_{}_{}",
        tag,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn save_article(backend: &Fullfold, title: &str) -> ItemId {
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{title}"),
            title: title.to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "第一段正文。\n\n第二段有 关键词 出现。\n".into(),
            html: "<p>正文</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone()
}

fn link_doc() -> QuietDoc {
    QuietDoc {
        library: "doc".into(),
        library_path: "/tmp/quiet-doc".into(),
        path: "doc/inbox/测试.xml".into(),
        last_rev: "rev-1".into(),
        last_synced_at: 1_700_000_000_000,
        synced_note_ids: Vec::new(),
        pending: Vec::new(),
        pending_remote_rev: String::new(),
        comment_ids: std::collections::BTreeMap::new(),
        excluded_note_ids: Vec::new(),
    }
}

fn item_dir(backend: &Fullfold, id: &ItemId) -> std::path::PathBuf {
    let mut path = backend.original_path(id).unwrap();
    while let Some(parent) = path.parent() {
        if parent.join("item.json").is_file() {
            return parent.to_path_buf();
        }
        path = parent.to_path_buf();
    }
    panic!("找不到条目目录");
}

#[test]
fn quiet_link_roundtrips_and_old_items_stay_compatible() {
    let base = temp_root("link");
    let lib = base.join("lib");
    let backend = Fullfold::open(&lib).unwrap();
    let id = save_article(&backend, "关联测试");

    // 未关联时 item.json 不写 quiet_doc：旧版本代码读到的是原样结构。
    let raw = std::fs::read_to_string(item_dir(&backend, &id).join("item.json")).unwrap();
    assert!(!raw.contains("quiet_doc"), "未关联不应写 quiet_doc：{raw}");

    let mut doc = link_doc();
    doc.synced_note_ids = vec!["hl_1".into()];
    doc.pending = vec![QuietPendingComment {
        highlight_id: "hl_2".into(),
        quote: "关键词".into(),
        note: "待推批注".into(),
        created_at: 12,
        op: fullfold_core::QuietNoteOp::Add,
        comment_id: String::new(),
    }];
    let item = backend.quiet_link(&id, doc.clone()).unwrap();
    assert_eq!(item.quiet_doc.as_ref(), Some(&doc));

    // 索引不是真相源：删掉索引后重开必须从 item.json 全量重建，quiet_path 也要填回来。
    drop(backend);
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(lib.join(".fullfold").join(name));
    }
    let backend = Fullfold::open(&lib).unwrap();
    let reloaded = backend.item(&id).unwrap();
    assert_eq!(reloaded.quiet_doc.as_ref(), Some(&doc));
    let linked = backend.quiet_linked().unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].id, id);
    assert_eq!(linked[0].doc, doc);

    // 解除关联：只清指针，不碰 item 本身。
    let item = backend.quiet_unlink(&id).unwrap();
    assert!(item.quiet_doc.is_none());
    assert!(backend.quiet_linked().unwrap().is_empty());

    // 删除的条目不再参与扫描。
    backend.quiet_link(&id, doc).unwrap();
    backend.trash(std::slice::from_ref(&id)).unwrap();
    assert!(backend.quiet_linked().unwrap().is_empty());

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn only_articles_can_link_quiet_docs() {
    let base = temp_root("image");
    let backend = Fullfold::open(&base.join("lib")).unwrap();
    // 1x1 合法 PNG data URI
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/pic.png".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/pic.png".into(),
            data_base64: Some(png.into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let id = backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone();
    let err = backend.quiet_link(&id, link_doc()).unwrap_err();
    assert!(err.to_string().contains("只有文章剪藏"), "{err}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_versions_save_list_read_and_advance_pointer() {
    let base = temp_root("versions");
    let backend = Fullfold::open(&base.join("lib")).unwrap();
    let id = save_article(&backend, "版本测试");
    backend.quiet_link(&id, link_doc()).unwrap();

    let first = backend
        .quiet_save_version(&id, "rev-2", "doc/inbox/测试.xml", 1_700_000_100_000, "# 正文一\n\n批注 A\n", true)
        .unwrap();
    assert_eq!(first.rev, "rev-2");
    assert!(first.file.starts_with("1700000100000-"), "{}", first.file);

    let second = backend
        .quiet_save_version(&id, "rev-3", "doc/inbox/测试.xml", 1_700_000_200_000, "# 正文二\n", true)
        .unwrap();
    let versions = backend.quiet_versions(&id).unwrap();
    assert_eq!(versions.len(), 2);
    // 新的在前
    assert_eq!(versions[0].file, second.file);
    assert_eq!(versions[1].file, first.file);
    assert_eq!(versions[0].rev, "rev-3");
    assert_eq!(versions[0].synced_at, 1_700_000_200_000);
    assert!(versions[0].bytes > 0);

    let content = backend.quiet_version_read(&id, &second.file).unwrap();
    assert!(content.contains("fullfold-quiet-version"), "{content}");
    assert!(content.contains("\"rev\":\"rev-3\""), "{content}");
    assert!(content.ends_with("# 正文二\n"), "{content}");

    // 指针推进到最新 rev 与时间。
    let item = backend.item(&id).unwrap();
    let doc = item.quiet_doc.unwrap();
    assert_eq!(doc.last_rev, "rev-3");
    assert_eq!(doc.last_synced_at, 1_700_000_200_000);

    // 路径穿越/子目录/盘符相对名一律拒绝。
    assert!(backend.quiet_version_read(&id, "../item.json").is_err());
    assert!(backend.quiet_version_read(&id, "sub/x.md").is_err());
    assert!(backend.quiet_version_read(&id, "C:x.md").is_err());
    assert!(backend.quiet_version_read(&id, "x.txt").is_err());

    // 解除关联后版本文件保留（存档不随指针删除）。
    backend.quiet_unlink(&id).unwrap();
    assert_eq!(backend.quiet_versions(&id).unwrap().len(), 2);

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_versions_are_capped_at_thirty_newest() {
    let base = temp_root("cap");
    let backend = Fullfold::open(&base.join("lib")).unwrap();
    let id = save_article(&backend, "版本上限");
    backend.quiet_link(&id, link_doc()).unwrap();
    for i in 0..35i64 {
        backend
            .quiet_save_version(
                &id,
                &format!("rev-{i}"),
                "doc/inbox/测试.xml",
                1_700_000_000_000 + i * 1000,
                &format!("正文 {i}"),
                true,
            )
            .unwrap();
    }
    let versions = backend.quiet_versions(&id).unwrap();
    assert_eq!(versions.len(), 30, "超过 30 份应删除最旧的");
    assert_eq!(versions[0].rev, "rev-34");
    assert_eq!(versions[29].rev, "rev-5");
    assert!(
        !versions.iter().any(|v| v.rev == "rev-4"),
        "最旧的版本应被清理"
    );
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_note_result_replaces_queue_and_prunes_synced_ids() {
    let base = temp_root("notes");
    let backend = Fullfold::open(&base.join("lib")).unwrap();
    let id = save_article(&backend, "批注推送");
    backend.quiet_link(&id, link_doc()).unwrap();
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![Highlight {
                    id: "hl_keep".into(),
                    start: 4,
                    end: 7,
                    quote: "关键词".into(),
                    color: "yellow".into(),
                    note: "批注".into(),
                    created_at: 1,
                }]),
                ..Default::default()
            },
        )
        .unwrap();

    let pending = vec![QuietPendingComment {
        highlight_id: "hl_pending".into(),
        quote: "关键词".into(),
        note: "还没推".into(),
        created_at: 2,
        op: fullfold_core::QuietNoteOp::Add,
        comment_id: String::new(),
    }];
    backend
        .quiet_note_result(
            &id,
            fullfold_core::QuietNoteReport {
                synced_ids: vec!["hl_keep".to_string(), "hl_gone".to_string()],
                pending: pending.clone(),
                new_rev: Some("rev-after-push".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    // 已同步 ID 只保留仍存在的 highlight；rev 指针推进。
    assert_eq!(doc.synced_note_ids, vec!["hl_keep".to_string()]);
    assert_eq!(doc.pending, pending);
    assert_eq!(doc.last_rev, "rev-after-push");

    // 队列有上限：超过 500 条只保留最新的。
    let many: Vec<QuietPendingComment> = (0..505)
        .map(|i| QuietPendingComment {
            highlight_id: format!("hl_{i}"),
            quote: "q".into(),
            note: format!("n{i}"),
            created_at: i,
            op: fullfold_core::QuietNoteOp::Add,
            comment_id: String::new(),
        })
        .collect();
    backend
        .quiet_note_result(
            &id,
            fullfold_core::QuietNoteReport {
                pending: many,
                ..Default::default()
            },
        )
        .unwrap();
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert_eq!(doc.pending.len(), 500);
    assert_eq!(doc.pending[0].highlight_id, "hl_5");
    assert_eq!(doc.pending[499].highlight_id, "hl_504");

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}
