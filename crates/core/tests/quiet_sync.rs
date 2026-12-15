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
                highlights: Some(vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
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

#[test]
fn quiet_apply_remote_rejects_empty_body_backs_up_updates_fts_and_reanchors_duplicate_quotes() {
    let base = temp_root("apply-remote");
    let backend = Fullfold::open(&base.join("lib")).unwrap();
    let original = "首段 关键词 甲。\n\n中段 关键词 乙，再来一次 关键词 丙。\n";
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/apply-remote".into(),
            title: "远端更新测试".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: original.into(),
            html: "<p>正文</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone();
    let mut doc = link_doc();
    doc.last_rev = "rev-1".into();
    doc.pending_remote_rev = "rev-2".into();
    backend.quiet_link(&id, doc).unwrap();

    // 3 处重复引文，分别位于第 1 次、第 2 次、第 3 次出现位置。
    let positions: Vec<usize> = original.match_indices("关键词").map(|(p, _)| p).collect();
    assert_eq!(positions.len(), 3);
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![
                    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl_first".into(),
                        start: positions[0],
                        end: positions[0] + "关键词".len(),
                        quote: "关键词".into(),
                        color: "yellow".into(),
                        note: "第一处".into(),
                        created_at: 1,
                    },
                    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl_third".into(),
                        start: positions[2],
                        end: positions[2] + "关键词".len(),
                        quote: "关键词".into(),
                        color: "blue".into(),
                        note: "第三处".into(),
                        created_at: 2,
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();

    // 1) 空正文/纯空白正文必须被拒绝：绝不覆盖本地文章，也不产生假备份或推进指针。
    let err = backend
        .quiet_apply_remote(&id, "   \n\t\n", "rev-empty", 1_700_000_050_000)
        .unwrap_err();
    assert!(err.to_string().contains("远端正文为空"), "{err}");
    let md_path = item_dir(&backend, &id).join("files/content.md");
    assert_eq!(std::fs::read_to_string(&md_path).unwrap(), original);
    assert!(backend.quiet_versions(&id).unwrap().is_empty(), "拒绝空正文时不得生成备份");
    let after_reject = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert_eq!(after_reject.last_rev, "rev-1");
    assert_eq!(after_reject.pending_remote_rev, "rev-2");

    // 2) 合法远端正文：前面新增若干字，3 处「关键词」整体后移。
    let updated = "新增导语。首段 关键词 甲。\n\n中段 关键词 乙，再来一次 关键词 丙。远端独有词组。\n";
    let new_positions: Vec<usize> = updated.match_indices("关键词").map(|(p, _)| p).collect();
    assert_eq!(new_positions.len(), 3);

    let outcome = backend
        .quiet_apply_remote(&id, updated, "rev-2", 1_700_000_100_000)
        .unwrap();
    // 备份必须完整保留旧正文。
    let backup = backend.quiet_version_read(&id, &outcome.backup.file).unwrap();
    assert!(backup.contains("首段 关键词 甲"), "{backup}");
    assert!(!backup.contains("远端独有词组"), "{backup}");
    // 本地 content.md 已更新为新正文。
    assert_eq!(std::fs::read_to_string(&md_path).unwrap(), updated);
    // 指针更新且待应用标记清零。
    let doc = outcome.item.quiet_doc.as_ref().unwrap();
    assert_eq!(doc.last_rev, "rev-2");
    assert_eq!(doc.last_synced_at, 1_700_000_100_000);
    assert!(doc.pending_remote_rev.is_empty());
    // 重复引文按就近偏移重锚：第一处仍锚到第 1 次，第三处锚到第 3 次而非退回第 1 次。
    let hl_first = outcome.item.highlights.iter().find(|h| h.id == "hl_first").unwrap();
    let hl_third = outcome.item.highlights.iter().find(|h| h.id == "hl_third").unwrap();
    assert_eq!(hl_first.start, new_positions[0]);
    assert_eq!(hl_first.end, new_positions[0] + "关键词".len());
    assert_eq!(hl_third.start, new_positions[2], "重复引文不得全部退回首次出现");
    assert_eq!(hl_third.end, new_positions[2] + "关键词".len());
    // FTS 全文索引同步更新。
    let hits = backend.search_groups("远端独有词组", None, 10).unwrap();
    assert!(
        hits.body_hits.iter().any(|h| h.id == id),
        "更新正文后 FTS 必须立即可搜：{:?}",
        hits.body_hits
    );

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_note_result_preserves_comment_ids_for_deleted_highlights_until_explicit_forget() {
    use fullfold_core::{QuietCommentSync, QuietNoteOp, QuietNoteReport};

    let base = temp_root("keep-comment-ids");
    let backend = Fullfold::open(&base.join("lib")).unwrap();
    let id = save_article(&backend, "连删批注映射保留");
    backend.quiet_link(&id, link_doc()).unwrap();
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![
                    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl_1".into(),
                        start: 0,
                        end: 3,
                        quote: "第一".into(),
                        color: "yellow".into(),
                        note: "批注1".into(),
                        created_at: 1,
                    },
                    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl_2".into(),
                        start: 4,
                        end: 7,
                        quote: "第二".into(),
                        color: "blue".into(),
                        note: "批注2".into(),
                        created_at: 2,
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();

    // 两条批注都已推送并记录 comment_id。
    backend
        .quiet_note_result(
            &id,
            QuietNoteReport {
                synced_ids: vec!["hl_1".into(), "hl_2".into()],
                comment_links: vec![
                    (
                        "hl_1".into(),
                        QuietCommentSync {
                            comment_id: "c1".into(),
                            reply_id: "r1".into(),
                            note: "批注1".into(),
                        },
                    ),
                    (
                        "hl_2".into(),
                        QuietCommentSync {
                            comment_id: "c2".into(),
                            reply_id: "r2".into(),
                            note: "批注2".into(),
                        },
                    ),
                ],
                ..Default::default()
            },
        )
        .unwrap();

    // 用户连续删除 hl_1 与 hl_2，item.highlights 变空。
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(Vec::new()),
                ..Default::default()
            },
        )
        .unwrap();

    // 第一笔推送先暂存 Delete(hl_1)：绝不能顺手把 hl_2 的 comment_id 剪掉！
    backend
        .quiet_note_result(
            &id,
            QuietNoteReport {
                pending: vec![QuietPendingComment {
                    highlight_id: "hl_1".into(),
                    quote: "第一".into(),
                    note: String::new(),
                    created_at: 1,
                    op: QuietNoteOp::Delete,
                    comment_id: "c1".into(),
                }],
                ..Default::default()
            },
        )
        .unwrap();
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert_eq!(doc.comment_ids.get("hl_1").map(|l| l.comment_id.as_str()), Some("c1"));
    assert_eq!(
        doc.comment_ids.get("hl_2").map(|l| l.comment_id.as_str()),
        Some("c2"),
        "连删批注时不得按 item.highlights 误删尚未推送删除的 comment_ids"
    );

    // 只有当 Delete(hl_1) 成功并通过 forget_links 显式移除时，才删除 hl_1；hl_2 仍保留。
    backend
        .quiet_note_result(
            &id,
            QuietNoteReport {
                forget_links: vec!["hl_1".into()],
                forget_synced: vec!["hl_1".into()],
                pending: Vec::new(),
                ..Default::default()
            },
        )
        .unwrap();
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert!(!doc.comment_ids.contains_key("hl_1"));
    assert_eq!(doc.comment_ids.get("hl_2").map(|l| l.comment_id.as_str()), Some("c2"));

    // 随后 Delete(hl_2) 成功并显式移除。
    backend
        .quiet_note_result(
            &id,
            QuietNoteReport {
                forget_links: vec!["hl_2".into()],
                forget_synced: vec!["hl_2".into()],
                pending: Vec::new(),
                ..Default::default()
            },
        )
        .unwrap();
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert!(doc.comment_ids.is_empty());
    assert!(doc.synced_note_ids.is_empty());

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_restore_writeback_keeps_pending_notes_and_converges_local_state() {
    let base = temp_root("restore-writeback");
    let backend = Fullfold::open(&base.join("lib")).unwrap();
    let id = save_article(&backend, "版本恢复写回一致性");
    let mut doc = link_doc();
    doc.last_rev = "rev-2".into();
    doc.pending_remote_rev = "rev-3".into();
    doc.pending = vec![QuietPendingComment {
        highlight_id: "hl_pending".into(),
        quote: "关键词".into(),
        note: "未推送的批注".into(),
        created_at: 9,
        op: fullfold_core::QuietNoteOp::Add,
        comment_id: String::new(),
    }];
    backend.quiet_link(&id, doc).unwrap();

    // 模拟版本恢复后的本地写回（与 quiet_restore_version 同一写回契约）。
    let restored_body = "# 旧版本正文\n\n恢复后的专属检索词。\n";
    let outcome = backend
        .quiet_apply_remote(&id, restored_body, "rev-restored", 1_700_000_300_000)
        .unwrap();
    let md_path = item_dir(&backend, &id).join("files/content.md");
    assert_eq!(std::fs::read_to_string(&md_path).unwrap(), restored_body);
    let backup = backend.quiet_version_read(&id, &outcome.backup.file).unwrap();
    assert!(backup.contains("第一段正文"), "恢复写回前应先备份旧本地正文：{backup}");
    let after = outcome.item.quiet_doc.unwrap();
    assert_eq!(after.last_rev, "rev-restored");
    assert!(after.pending_remote_rev.is_empty());
    assert_eq!(after.pending.len(), 1, "恢复正文不能丢掉未推送的批注队列");
    let hits = backend.search_groups("恢复后的专属检索词", None, 10).unwrap();
    assert!(hits.body_hits.iter().any(|h| h.id == id));

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}
