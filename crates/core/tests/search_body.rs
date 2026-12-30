//! 正文副表（P2）：建表不破坏旧表、后台回填断点续跑、摘要高亮标记、
//! 标题/正文分组与相关度排序、短词保持 P1 语义。

use std::path::Path;

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold,
    ScopeFilter, Sort,
};

fn capture_article(backend: &Fullfold, title: &str, url: &str, markdown: &str) -> String {
    let payload = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("作者".to_string()),
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: String::new(),
            text: String::new(),
            reading_min: 3,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: Vec::new(),
        folders: Vec::new(),
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "文章应入库成功");
    report.items[0].clone()
}

/// 模拟 P1 旧库：删掉正文副表、rowid 映射与回填标记，再重新打开。
fn strip_body_index(library: &Path) {
    let conn = rusqlite::Connection::open(library.join(".fullfold").join("index.db")).unwrap();
    conn.execute_batch(
        "DROP TABLE IF EXISTS items_fts_body;
         DROP TABLE IF EXISTS body_rows;
         DELETE FROM meta WHERE key IN ('body_backfill_done', 'body_backfill_cursor');",
    )
    .unwrap();
}

/// 从主搜索列里能搜到的条目 ID 集合（P1 语义，含正文）。
fn query_ids(backend: &Fullfold, text: &str, scope: Option<ScopeFilter>) -> Vec<String> {
    backend
        .query(
            &Filter {
                text: text.to_string(),
                scope,
                ..Filter::default()
            },
            Sort::AddedDesc,
            0,
            100,
        )
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect()
}

#[test]
fn old_db_upgrade_keeps_old_search_and_backfill_fills_body_group() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id_a = capture_article(
        &backend,
        "海边日落合集",
        "https://example.com/a",
        "# 海边日落合集\n\n这是第一篇关于海边日落的正文，提到潮汐与灯塔。",
    );
    let id_b = capture_article(
        &backend,
        "无关标题乙",
        "https://example.com/b",
        "# 无关标题乙\n\n这篇正文里也写到海边日落，还有沙滩和鸥鸟。",
    );
    drop(backend);

    strip_body_index(&library);

    // 旧库升级：旧搜索立刻可用，正文组为空（尚未回填）。
    let backend = Fullfold::open(&library).unwrap();
    let ids = query_ids(&backend, "海边日落", None);
    assert!(ids.contains(&id_a), "旧表搜索必须照常命中标题篇");
    assert!(ids.contains(&id_b), "旧表搜索必须照常命中正文篇");
    let groups = backend.search_groups("海边日落", None, 10).unwrap();
    assert_eq!(groups.body_total, 0, "未回填前正文组应为空");

    // 回填完成后正文组补齐，且不重复计入标题组。
    let mut guard = 0;
    while backend.backfill_body_step(1).unwrap() > 0 {
        guard += 1;
        assert!(guard < 100, "回填应能在有限步内完成");
    }
    let groups = backend.search_groups("海边日落", None, 10).unwrap();
    assert_eq!(groups.title_total, 1, "标题命中只收标题/元数据命中的一篇");
    assert_eq!(groups.title_hits[0].id, id_a);
    assert_eq!(groups.body_total, 1, "正文命中只收仅正文命中的一篇");
    assert_eq!(groups.body_hits[0].id, id_b);
}

#[test]
fn backfill_resumes_across_restarts_and_finishes_once() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    for (index, word) in ["潮汐", "灯塔", "鸥鸟"].iter().enumerate() {
        capture_article(
            &backend,
            &format!("样本第 {index} 篇"),
            &format!("https://example.com/r{index}"),
            &format!("# 样本第 {index} 篇\n\n正文记录：{word} 与航行日志。"),
        );
    }
    drop(backend);
    strip_body_index(&library);

    // 第一次运行只处理 1 条就「中断」。
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.backfill_body_step(1).unwrap(), 1);
    drop(backend);

    // 重启后续跑：先 1 条，再 1 条，最后一步报告完成。
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.backfill_body_step(1).unwrap(), 1);
    assert_eq!(backend.backfill_body_step(1).unwrap(), 1);
    assert_eq!(backend.backfill_body_step(10).unwrap(), 0, "0 表示已回填完成");
    assert_eq!(
        backend.backfill_body_step(10).unwrap(),
        0,
        "完成后再调用仍返回 0（幂等）"
    );
    let groups = backend.search_groups("航行日志", None, 10).unwrap();
    assert_eq!(groups.body_total, 3, "三条正文都应回填后可命中");
}

#[test]
fn snippet_carries_highlight_markers_and_bm25_orders_body_group() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let _title_hit = capture_article(
        &backend,
        "设计系统实践",
        "https://example.com/t",
        "# 设计系统实践\n\n标题已经命中，不应进入正文组。",
    );
    let dense = capture_article(
        &backend,
        "组件规范甲",
        "https://example.com/d",
        "# 组件规范甲\n\n设计系统 设计系统 设计系统 设计系统 设计系统。",
    );
    let sparse = capture_article(
        &backend,
        "组件规范乙",
        "https://example.com/s",
        "# 组件规范乙\n\n前言很长但只提一次设计系统，其余内容讲别的。",
    );

    let groups = backend.search_groups("设计系统", None, 10).unwrap();
    assert_eq!(groups.title_total, 1, "标题命中独立成组");
    assert_eq!(groups.body_total, 2, "两篇仅正文命中");
    assert_eq!(groups.body_hits.len(), 2);
    // bm25：词频高的文档排前。
    assert_eq!(groups.body_hits[0].id, dense, "高频篇应排在前");
    assert_eq!(groups.body_hits[1].id, sparse);
    for hit in &groups.body_hits {
        assert!(
            hit.snippet.contains('\u{1}') && hit.snippet.contains('\u{2}'),
            "摘要必须带命中标记：{}",
            hit.snippet
        );
        assert!(hit.snippet.contains("设计系统"), "摘要应围绕命中词：{}", hit.snippet);
    }
}

#[test]
fn short_tokens_keep_p1_semantics_without_body_group() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id = capture_article(
        &backend,
        "航行日志",
        "https://example.com/short",
        "# 航行日志\n\n清晨海风很稳，适合出航。",
    );

    // 就地查询（P1 语义）：2 字词仍能在正文列命中。
    let ids = query_ids(&backend, "海风", Some(ScopeFilter::Clips));
    assert_eq!(ids, vec![id.clone()], "2 字正文命中保持 P1 行为");

    // 面板分组：1–2 字中文短词同样进入正文组，摘要围绕命中词并带标记。
    let groups = backend.search_groups("海风", None, 10).unwrap();
    assert_eq!(groups.title_total, 0);
    assert_eq!(groups.body_total, 1, "2 字短词必须命中正文组");
    assert_eq!(groups.body_hits[0].id, id);
    let snippet = &groups.body_hits[0].snippet;
    assert!(
        snippet.contains('\u{1}') && snippet.contains('\u{2}'),
        "短词摘要必须带命中标记：{snippet}"
    );
    assert!(snippet.contains("海风"), "摘要应围绕命中词：{snippet}");

    // 3 字以上同样进入正文组。
    let groups = backend.search_groups("海风很稳", None, 10).unwrap();
    assert_eq!(groups.body_total, 1);
    assert_eq!(groups.body_hits[0].id, id);
}

#[test]
fn single_char_and_multi_short_tokens_hit_body_group() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let both = capture_article(
        &backend,
        "甲篇",
        "https://example.com/one",
        "# 甲篇\n\n潮汐起落，灯塔守望。",
    );
    let only_tide = capture_article(
        &backend,
        "乙篇",
        "https://example.com/two",
        "# 乙篇\n\n这里只写潮汐，没有别的。",
    );

    // 单字：两篇都命中正文组。
    let groups = backend.search_groups("潮", None, 10).unwrap();
    assert_eq!(groups.body_total, 2, "单字中文应命中正文组");
    // 多短词组合：两个词都必须出现在正文里，只剩一篇。
    let groups = backend.search_groups("潮 灯塔", None, 10).unwrap();
    assert_eq!(groups.body_total, 1, "多短词组合按 AND 语义");
    assert_eq!(groups.body_hits[0].id, both);
    // 短词 + 长词混合：短词限定正文，长词走 FTS，同样只命中一篇。
    let groups = backend.search_groups("潮汐 灯塔守望", None, 10).unwrap();
    assert_eq!(groups.body_total, 1);
    assert_eq!(groups.body_hits[0].id, both);
    assert_ne!(groups.body_hits[0].id, only_tide);
}


#[test]
fn trash_restore_and_purge_keep_body_index_consistent() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id = capture_article(
        &backend,
        "回收测试",
        "https://example.com/trash",
        "# 回收测试\n\n正文里写着灯塔与潮汐。",
    );

    backend.trash(&[id.clone()]).unwrap();
    let groups = backend.search_groups("灯塔与潮汐", None, 10).unwrap();
    assert_eq!(groups.body_total, 0, "回收站条目不应出现在正文组");

    backend.restore(&[id.clone()]).unwrap();
    let groups = backend.search_groups("灯塔与潮汐", None, 10).unwrap();
    assert_eq!(groups.body_total, 1, "恢复后正文命中应重新可见");

    backend.trash(&[id.clone()]).unwrap();
    backend.purge(&[id.clone()]).unwrap();
    let groups = backend.search_groups("灯塔与潮汐", None, 10).unwrap();
    assert_eq!(groups.body_total, 0, "彻底删除后正文索引必须清掉");
}

#[test]
fn full_rebuild_resets_body_index_then_backfill_restores_it() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id = capture_article(
        &backend,
        "重建测试",
        "https://example.com/rebuild",
        "# 重建测试\n\n重建之后正文也应可搜：珊瑚礁与海流。",
    );

    backend.rescan(&mut |_| {}).unwrap();
    let groups = backend.search_groups("珊瑚礁与海流", None, 10).unwrap();
    assert_eq!(groups.body_total, 0, "重建后正文组先空着，等后台回填");
    let ids = query_ids(&backend, "珊瑚礁与海流", None);
    assert_eq!(ids, vec![id.clone()], "重建后旧搜索立即可用");

    while backend.backfill_body_step(10).unwrap() > 0 {}
    let groups = backend.search_groups("珊瑚礁与海流", None, 10).unwrap();
    assert_eq!(groups.body_total, 1, "回填后正文组恢复");
    assert_eq!(groups.body_hits[0].id, id);
}

#[test]
fn new_capture_after_backfill_done_is_searchable_immediately() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    capture_article(
        &backend,
        "第一篇",
        "https://example.com/first",
        "# 第一篇\n\n先有的正文，讲潮汐。",
    );
    while backend.backfill_body_step(10).unwrap() > 0 {}

    // 完成标记写下之后，新捕获的文章必须自带正文行、无需再等回填。
    let id = capture_article(
        &backend,
        "第二篇",
        "https://example.com/second",
        "# 第二篇\n\n后写进来的正文，提到珊瑚礁的分布。",
    );
    assert_eq!(
        backend.backfill_body_step(10).unwrap(),
        0,
        "已完成回填不应再处理旧条目"
    );
    let groups = backend.search_groups("珊瑚礁的分布", None, 10).unwrap();
    assert_eq!(groups.body_total, 1);
    assert_eq!(groups.body_hits[0].id, id);
}

#[test]
fn empty_query_returns_no_groups() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    capture_article(
        &backend,
        "任意",
        "https://example.com/any",
        "# 任意\n\n随便写点内容。",
    );
    let groups = backend.search_groups("   ", None, 10).unwrap();
    assert!(groups.title_hits.is_empty());
    assert!(groups.body_hits.is_empty());
    assert_eq!(groups.title_total, 0);
    assert_eq!(groups.body_total, 0);
}

#[test]
fn recapture_overwrite_rebuilds_full_text_search_from_committed_body() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id = capture_article(
        &backend,
        "旧标题",
        "https://example.com/recapture-search",
        "# 旧标题\n\n旧正文提到旧潮汐与灯塔。",
    );
    while backend.backfill_body_step(10).unwrap() > 0 {}
    assert_eq!(query_ids(&backend, "旧潮汐", None), vec![id.clone()]);

    let payload = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: true,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/recapture-search".to_string(),
            title: "新标题".to_string(),
            site: "example.com".to_string(),
            author: Some("作者".to_string()),
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: "# 新标题\n\n新正文提到珊瑚礁与海流。".to_string(),
            html: String::new(),
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: Vec::new(),
        folders: Vec::new(),
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    };
    let report = backend
        .apply_article_recapture(
            &id,
            &payload,
            fullfold_core::recapture::RecaptureChoice::Overwrite,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.items, vec![id.clone()]);
    assert!(query_ids(&backend, "旧潮汐", None).is_empty(), "旧正文关键词不得再命中");
    assert_eq!(query_ids(&backend, "珊瑚礁", None), vec![id.clone()]);
    let groups = backend.search_groups("珊瑚礁", None, 10).unwrap();
    assert_eq!(groups.body_total, 1);
    assert_eq!(groups.body_hits[0].id, id);
    let groups = backend.search_groups("旧潮汐", None, 10).unwrap();
    assert_eq!(groups.body_total, 0);
    assert_eq!(groups.title_total, 0);
}

#[test]
fn interrupted_recapture_swap_rolls_back_uncommitted_new_files_on_open() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let id = capture_article(
        &backend,
        "中断恢复",
        "https://example.com/interrupted",
        "# 中断恢复\n\n原始正文一直完整。",
    );
    let original = backend.original_path(&id).unwrap();
    let item_dir = original.parent().unwrap().parent().unwrap().to_path_buf();
    let files = item_dir.join("files");
    let old_content = fs::read_to_string(files.join("content.md")).unwrap();
    let item_json = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let added_at = backend.item(&id).unwrap().added_at;
    let stamp = "teststamp";
    let prev = item_dir.join(format!(".recapture-prev-{stamp}"));
    drop(backend);

    // 模拟：旧 files 已改名到 prev，新 files 已就位，但 item.json 还未替换时崩溃。
    fs::rename(&files, &prev).unwrap();
    fs::create_dir_all(files.join("inline")).unwrap();
    fs::write(files.join("content.md"), "# 中断恢复\n\n半套新正文。").unwrap();
    assert_eq!(fs::read_to_string(item_dir.join("item.json")).unwrap(), item_json);
    fs::write(
        library.join(".fullfold/recapture.journal"),
        serde_json::json!({
            "format": 1,
            "item_id": id,
            "added_at": added_at,
            "stamp": stamp,
        })
        .to_string(),
    )
    .unwrap();
    // 重新打开：应回滚到完整上一版，不能留下半套新正文。
    let reopened = Fullfold::open(&library).unwrap();
    let path = reopened.original_path(&id).unwrap();
    let content = fs::read_to_string(path.parent().unwrap().parent().unwrap().join("files/content.md")).unwrap();
    assert_eq!(content, old_content);
    assert!(!item_dir.join(format!(".recapture-prev-{stamp}")).exists());
    // 清理测试里写坏的 journal（added_at 非法会被拒绝并忽略）。
    let _ = fs::remove_file(library.join(".fullfold/recapture.journal"));
}
