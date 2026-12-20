use super::*;

fn entry(
    article: &str,
    title: &str,
    dest: &str,
    author: Option<&str>,
    url: &str,
    added_at: i64,
    index: u32,
) -> ClipImageEntry {
    ClipImageEntry {
        article_id: article.into(),
        article_title: title.into(),
        author: author.map(str::to_string),
        source_url: Some(url.into()),
        added_at,
        published_at: None,
        dest: dest.into(),
        index,
        total: 1,
        width: 10,
        height: 10,
        file_path: None,
        unavailable: None,
        gallery_id: None,
        gallery_trashed: false,
        gallery_unconfirmed: false,
    }
}

#[::core::prelude::v1::test]
fn filters_combine_article_author_site_time_and_query() {
    let mut state = ClipImagesState::default();
    state.catalog.entries = vec![
        entry(
            "a1",
            "海边日落",
            "files/inline/1.png",
            Some("作者甲"),
            "https://example.com/p/1",
            1_700_000_000_000,
            1,
        ),
        entry(
            "a2",
            "城市夜景",
            "files/inline/2.png",
            Some("作者乙"),
            "https://blog.example.org/p/2",
            1_735_689_600_000,
            1,
        ),
    ];
    assert_eq!(state.visible_entries().len(), 2);
    state.author = Some("作者甲".into());
    assert_eq!(state.visible_entries().len(), 1);
    state.author = None;
    state.site = Some("example.com".into());
    assert_eq!(state.visible_entries().len(), 1);
    state.site = None;
    state.year = Some(2025);
    let years = state.years();
    assert!(years.contains(&2025));
    assert_eq!(state.visible_entries()[0].article_id, "a2");
    state.year = None;
    state.query = "日落".into();
    assert_eq!(state.visible_entries()[0].article_id, "a1");
    state.query = "作者乙".into();
    assert_eq!(state.visible_entries()[0].article_id, "a2");
    state.query.clear();
    state.article = Some("a2".into());
    assert_eq!(state.visible_entries().len(), 1);
}

#[::core::prelude::v1::test]
fn batch_result_updates_gallery_statuses_and_reports_truthful_counts() {
    let mut state = ClipImagesState::default();
    state.catalog.entries = vec![
        entry("a1", "一", "d1", None, "https://example.com", 1, 1),
        entry("a1", "一", "d2", None, "https://example.com", 1, 2),
        entry("a1", "一", "d3", None, "https://example.com", 1, 3),
    ];
    let result = AdoptBatchResult {
        items: vec![
            AdoptBatchItem {
                article_id: "a1".into(),
                dest: "d1".into(),
                outcome: Ok(AdoptImageOutcome::Added { id: "g1".into() }),
            },
            AdoptBatchItem {
                article_id: "a1".into(),
                dest: "d2".into(),
                outcome: Ok(AdoptImageOutcome::AlreadyInGallery { id: "g2".into() }),
            },
            AdoptBatchItem {
                article_id: "a1".into(),
                dest: "d3".into(),
                outcome: Ok(AdoptImageOutcome::LinkUnsupported { reason: "跨卷".into() }),
            },
        ],
    };
    let counts = state.apply_batch_result_submitted(5, &result);
    assert_eq!(counts.submitted, 5);
    assert_eq!((counts.added, counts.already, counts.trashed), (1, 1, 0));
    assert_eq!((counts.copy_needed, counts.failed), (1, 2), "缺失的提交项必须计入失败");
    assert_eq!(state.in_gallery_count(), 2);
    assert_eq!(state.catalog.entries[1].gallery_id.as_deref(), Some("g2"));
    assert_eq!(state.catalog.entries[2].gallery_id, None);
    let summary = batch_summary_copy(&counts);
    assert!(summary.contains("已选 5 张"));
    assert!(summary.contains("新增 1 张"));
    assert!(summary.contains("重复 1 张"));
    assert!(summary.contains("失败 2 张"));
    assert!(summary.contains("保存副本"));
}

#[::core::prelude::v1::test]
fn unconfirmed_entries_are_not_counted_as_in_gallery_and_clear_after_adopt() {
    let mut state = ClipImagesState::default();
    let mut legacy = entry("a1", "旧图", "d1", None, "https://example.com/p", 1, 1);
    legacy.gallery_unconfirmed = true;
    state.catalog.entries = vec![legacy];
    assert_eq!(state.in_gallery_count(), 0, "未确认不得计为已入库");
    assert_eq!(state.trashed_count(), 0);
    assert_eq!(state.unconfirmed_count(), 1);
    let result = AdoptBatchResult {
        items: vec![AdoptBatchItem {
            article_id: "a1".into(),
            dest: "d1".into(),
            outcome: Ok(AdoptImageOutcome::AlreadyInGallery { id: "g1".into() }),
        }],
    };
    state.apply_batch_result(&result);
    assert_eq!(state.in_gallery_count(), 1);
    assert_eq!(state.unconfirmed_count(), 0);
    assert_eq!(state.catalog.entries[0].gallery_id.as_deref(), Some("g1"));
}

#[::core::prelude::v1::test]
fn merging_pages_dedupes_and_tracks_partial_then_complete_scope() {
    let mut state = ClipImagesState::default();
    state.begin_reload(1);
    assert!(!state.all_loaded(), "刚发起加载不能当作全部");
    let page0 = ClipImagePage {
        entries: vec![entry("a1", "一", "d1", None, "https://example.com", 2, 1)],
        total: 2,
        next_offset: Some(1),
        pending_articles: 1,
        unreadable_articles: 0,
    };
    assert!(!state.merge_page(0, page0));
    assert!(!state.all_loaded(), "仍分页或待整理时不能把部分当全部");
    let page1 = ClipImagePage {
        entries: vec![entry("a2", "二", "d2", None, "https://example.com", 1, 1)],
        total: 2,
        next_offset: None,
        pending_articles: 1,
        unreadable_articles: 0,
    };
    assert!(state.merge_page(1, page1));
    assert!(!state.all_loaded(), "待整理旧剪藏时仍不是全部");
    state.pending_articles = 0;
    assert!(state.all_loaded());
    assert_eq!(state.catalog.entries.len(), 2);
    assert_eq!(state.total, 2);
    assert_eq!(state.unconfirmed_count(), 0);
}

#[::core::prelude::v1::test]
fn reset_for_library_invalidates_inflight_pagination_and_pending_counts() {
    let mut state = ClipImagesState::default();
    state.begin_reload(7);
    state.active = true;
    state.total = 5;
    state.pending_articles = 2;
    state.next_offset = Some(120);
    state.page_inflight = true;
    state.backfill_inflight = true;
    state.selected = vec![ClipImageKey {
        article_id: "a1".into(),
        dest: "d1".into(),
    }];
    state.retry_inflight = true;
    state.reset_for_library();
    assert!(!state.active);
    assert_eq!(state.request_id, 0);
    assert_eq!(state.total, 0);
    assert_eq!(state.pending_articles, 0);
    assert_eq!(state.next_offset, None);
    assert!(!state.page_inflight && !state.backfill_inflight);
    assert!(!state.retry_inflight);
    assert!(state.selected.is_empty());
    assert_eq!(state.thumb_round, 0);
}

#[::core::prelude::v1::test]
fn selection_toggle_select_all_shift_and_single_skip_unavailable() {
    let mut state = ClipImagesState::default();
    let mut bad = entry("a1", "一", "bad", None, "https://example.com", 1, 2);
    bad.unavailable = Some("缺失".into());
    let list = vec![
        entry("a1", "一", "ok0", None, "https://example.com", 1, 1),
        bad,
        entry("a1", "一", "ok1", None, "https://example.com", 1, 3),
        entry("a1", "一", "ok2", None, "https://example.com", 1, 4),
    ];
    state.select_all_visible(&list);
    assert_eq!(state.selected.len(), 3, "全选排除不可用项");
    let key = ClipImageKey::of(&list[0]);
    state.toggle_selected(key, &list);
    assert_eq!(state.selected.len(), 2);
    state.toggle_selected(ClipImageKey::of(&list[1]), &list);
    assert_eq!(state.selected.len(), 2, "不可用项不可切换");
    assert!(!state.select_single_visible(1, &list));
    assert!(state.select_single_visible(2, &list));
    assert_eq!(state.selected.len(), 1);
    assert!(state.select_range_visible(Some(0), 3, &list));
    assert_eq!(
        state.selected.iter().map(|k| k.dest.as_str()).collect::<Vec<_>>(),
        vec!["ok0", "ok1", "ok2"],
        "Shift 连选跳过中间不可用项"
    );
    assert!(!state.select_range_visible(Some(0), 1, &list), "Shift 点到不可用项不改选择");
    assert_eq!(state.selected.len(), 3);
    let hidden = ClipImageKey {
        article_id: "a9".into(),
        dest: "hidden".into(),
    };
    state.selected.push(hidden);
    state.toggle_selected(
        ClipImageKey {
            article_id: "a9".into(),
            dest: "hidden".into(),
        },
        &list,
    );
    assert_eq!(state.selected.len(), 4, "不可见项不能被悄悄切换");
}

#[::core::prelude::v1::test]
fn filter_prunes_hidden_selection_explicitly_and_refresh_clears_it() {
    let mut state = ClipImagesState::default();
    state.catalog.entries = vec![
        entry(
            "a1",
            "海边",
            "d1",
            Some("作者甲"),
            "https://example.com/1",
            10,
            1,
        ),
        entry(
            "a2",
            "城市",
            "d2",
            Some("作者乙"),
            "https://example.com/2",
            9,
            1,
        ),
    ];
    state.select_all_visible(&state.catalog.entries.clone());
    assert_eq!(state.selected.len(), 2);
    state.author = Some("作者甲".into());
    let visible = state.visible_entries();
    let removed = state.retain_selection_visible(&visible);
    assert_eq!(removed, 1, "筛选隐藏的选中项必须被明确统计并清除");
    assert_eq!(
        state.selected,
        vec![ClipImageKey {
            article_id: "a1".into(),
            dest: "d1".into()
        }]
    );
    // 刷新重载：清空选择、重试失败缩略图，并递增轮次丢弃旧回包。
    let thumb_key = (PathBuf::from("/tmp/example/a.png"), 512);
    let old_round = state.thumb_round;
    state.retry_inflight = true;
    state.begin_reload(3);
    assert!(state.selected.is_empty());
    assert!(state.thumb_failed.is_empty());
    assert!(state.thumb_round > old_round);
    assert!(!state.retry_inflight, "刷新必须重置重试在飞状态");
    assert!(
        !state.apply_thumb_result(old_round, thumb_key.clone(), None),
        "旧轮次的失败回包不得污染刷新后的状态"
    );
    assert!(state.thumb_failed.is_empty());
}

#[::core::prelude::v1::test]
fn thumb_failure_sets_failed_and_refresh_allows_retry() {
    let mut state = ClipImagesState::default();
    state.begin_reload(1);
    let round = state.thumb_round;
    let key = (PathBuf::from("/tmp/example/b.png"), 512);
    state.thumb_pending.insert(key.clone());
    assert!(state.apply_thumb_result(round, key.clone(), None));
    assert!(state.thumb_failed.contains(&key));
    // 刷新清空失败与在飞，重新请求可成功；旧的迟到成功也不得覆盖。
    state.begin_reload(1);
    assert!(!state.thumb_failed.contains(&key));
    assert!(!state.thumb_pending.contains(&key));
    let new_round = state.thumb_round;
    state.thumb_pending.insert(key.clone());
    assert!(state.apply_thumb_result(
        new_round,
        key.clone(),
        Some(PathBuf::from("/tmp/cache/b.jpg"))
    ));
    assert!(!state.thumb_failed.contains(&key));
    assert!(state.thumbs.contains_key(&key));
    state.thumb_pending.remove(&key);
    state.thumb_failed.insert(key.clone());
    assert!(!state.apply_thumb_result(round, key.clone(), Some(PathBuf::from("/old"))));
    assert!(state.thumb_failed.contains(&key), "迟到旧轮次不得清除新状态");
}

#[::core::prelude::v1::test]
fn source_cache_rejects_stale_sequence_and_library_reset() {
    let mut state = ClipImagesState::default();
    let item_id = "img_1".to_string();
    let first = state.begin_source_request(&item_id);
    let second = state.begin_source_request(&item_id);
    assert!(second > first);
    assert!(
        !state.apply_source_result(&item_id, first, Ok(Vec::new())),
        "旧 source_seq 回包不得覆盖新请求"
    );
    assert!(state.sources[&item_id].result.is_none());
    let fresh = vec![ResolvedItemSource {
        article_id: "a1".into(),
        dest: "d1".into(),
        article_title: "文章".into(),
        author: None,
        source_url: None,
        added_at: 1,
        published_at: None,
        index: 1,
        total: 1,
        file_path: None,
    }];
    assert!(state.apply_source_result(&item_id, second, Ok(fresh)));
    assert_eq!(state.sources[&item_id].result.as_ref().unwrap().as_ref().unwrap().len(), 1);
    // 删掉缓存后旧回包直接忽略；切库清空。
    state.sources.remove(&item_id);
    assert!(!state.apply_source_result(&item_id, second, Ok(Vec::new())));
    state.begin_source_request(&item_id);
    state.reset_for_library();
    assert!(state.sources.is_empty());
    assert_eq!(state.source_seq, 0);
}

#[::core::prelude::v1::test]
fn pick_summary_counts_selected_new_duplicate_trashed_unconfirmed() {
    let dests = vec![
        "files/inline/a.png".to_string(),
        "files/inline/b.png".to_string(),
        "files/inline/c.png".to_string(),
        "files/inline/d.png".to_string(),
        "files/inline/e.png".to_string(),
        "files/inline/f.png".to_string(),
    ];
    let mut statuses = HashMap::new();
    statuses.insert("files/inline/a.png".into(), ArticleImageState::Available);
    statuses.insert(
        "files/inline/b.png".into(),
        ArticleImageState::InGallery { id: "g1".into() },
    );
    statuses.insert(
        "files/inline/c.png".into(),
        ArticleImageState::InTrash { id: "g2".into() },
    );
    statuses.insert(
        "files/inline/d.png".into(),
        ArticleImageState::Unusable { reason: "缺失".into() },
    );
    statuses.insert(
        "files/inline/f.png".into(),
        ArticleImageState::InGalleryUnlinked { id: "g3".into() },
    );
    // e 状态缺失 → 未确认。
    let selected: HashSet<String> = [
        "files/inline/a.png",
        "files/inline/b.png",
        "files/inline/c.png",
        "files/inline/d.png",
        "files/inline/e.png",
        "files/inline/f.png",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let summary = pick_summary(&dests, &statuses, &selected);
    assert_eq!(summary.usable_count, 5, "不可用项不计入可选范围");
    assert_eq!(
        (
            summary.selected,
            summary.new_count,
            summary.duplicate_count,
            summary.unlinked_count,
            summary.trashed_count,
            summary.unconfirmed_count
        ),
        (5, 1, 1, 1, 1, 1)
    );
    assert!(!summary.all_existing());
    let text = pick_summary_copy(&summary);
    assert!(text.contains("已选 5 张"));
    assert!(text.contains("新增 1 张"));
    assert!(text.contains("跳过 1 张重复图片"));
    assert!(text.contains("补记 1 张出处"));
    assert!(text.contains("未确认 1 张"));
    assert!(text.contains("1 张在回收站"));
    let usable = pick_usable_keys(&dests, &statuses);
    assert!(!usable.contains(&"files/inline/d.png".to_string()));

    let existing_selected: HashSet<String> =
        ["files/inline/b.png"].into_iter().map(str::to_string).collect();
    let existing = pick_summary(&dests, &statuses, &existing_selected);
    assert!(existing.all_existing(), "全部已入库时应切换为查看已有图片");
    assert_eq!(pick_summary_copy(&existing), "已选 1 张，新增 0 张，跳过 1 张重复图片。");

    // 已在图库但当前文章缺出处：不能当作已存在而只查看；需提交补记出处。
    let unlinked_selected: HashSet<String> =
        ["files/inline/f.png"].into_iter().map(str::to_string).collect();
    let unlinked = pick_summary(&dests, &statuses, &unlinked_selected);
    assert_eq!(unlinked.unlinked_count, 1);
    assert_eq!(unlinked.duplicate_count, 0);
    assert!(!unlinked.all_existing(), "缺出处必须可补记，不能只定位已有图片");
    assert!(pick_summary_copy(&unlinked).contains("补记 1 张出处"));
}

fn sample_pick_article(id: &str, title: &str) -> Item {
    Item {
        id: id.to_string(),
        title: title.to_string(),
        note: String::new(),
        tags: Vec::new(),
        folders: Vec::new(),
        favorite: false,
        kind: ItemKind::Article,
        status: ItemStatus::Inbox,
        added_at: 0,
        original_filename: "content.md".to_string(),
        ext: "md".to_string(),
        bytes: 0,
        width: 0,
        height: 0,
        sha256: String::new(),
        palette: Vec::new(),
        source_path: None,
        source_url: None,
        author: None,
        published_at: None,
        excerpt: None,
        reading_min: 1,
        duration_ms: 0,
        expected_bytes: None,
        platform: None,
        video_file: None,
        videos: Vec::new(),
        cover: None,
        inline_images: Vec::new(),
        image_widths: Default::default(),
        site_icon: None,
        author_avatar: None,
        render: None,
        read: false,
        read_progress: 0.0,
        highlights: Vec::new(),
        image_notes: Vec::new(),
        video_notes: Vec::new(),
        failed_images: Vec::new(),
        failed_images_dismissed: false,
        deleted_at: None,
        quiet_doc: None,
        rating: 0,
        sources: Vec::new(),
        template: None,
        is_live_photo: false,
        live_photo_video: None,
    }
}

#[::core::prelude::v1::test]
fn reader_image_pick_entry_builds_sheet_state_for_articles_with_images() {
    let mut article = sample_pick_article("cap_pick", "示例文章");
    article.inline_images = vec![InlineImage {
        path: "files/inline/a.png".into(),
        width: 640,
        height: 480,
    }];
    let (sheet, dests) =
        crate::ui::image_pick::build_image_pick_sheet(&article, None).expect("文章含正文配图应可进入挑选配图浮层");
    assert_eq!(sheet.article_id, "cap_pick");
    assert_eq!(sheet.article_title, "示例文章");
    assert!(sheet.selected.is_empty());
    assert_eq!(dests, vec!["files/inline/a.png".to_string()]);

    assert!(
        crate::ui::image_pick::build_image_pick_sheet(&sample_pick_article("cap_empty", "无图"), None).is_none(),
        "无正文配图不应进入空浮层"
    );
    let mut image = sample_pick_article("img_1", "图片");
    image.kind = ItemKind::Image;
    image.inline_images = article.inline_images.clone();
    assert!(
        crate::ui::image_pick::build_image_pick_sheet(&image, None).is_none(),
        "仅文章条目可进入挑选配图"
    );
}

#[::core::prelude::v1::test]
fn clear_thumb_cache_discards_paths_failures_and_rejects_stale_round() {
    let mut state = ClipImagesState::default();
    let key = (PathBuf::from("cover.png"), 512);
    let other = (PathBuf::from("other.png"), 1024);
    state.thumbs.insert(key.clone(), PathBuf::from("/tmp/old-cover.jpg"));
    state.thumb_pending.insert(key.clone());
    state.thumb_failed.insert(other.clone());
    let old_round = state.thumb_round;

    state.clear_thumb_cache();

    assert!(state.thumbs.is_empty(), "旧缩略图路径必须立即清空");
    assert!(state.thumb_pending.is_empty(), "在途登记必须清空");
    assert!(state.thumb_failed.is_empty(), "失败状态必须清空");
    assert_ne!(state.thumb_round, old_round, "清理必须推进缩略图轮次");
    assert!(
        !state.apply_thumb_result(old_round, key.clone(), Some(PathBuf::from("/tmp/late.jpg"))),
        "清理前发出的迟到回包必须丢弃，绝不能写回已删路径"
    );
    assert!(state.thumbs.is_empty());

    let round = state.thumb_round;
    state.thumb_pending.insert(key.clone());
    assert!(state.apply_thumb_result(round, key.clone(), Some(PathBuf::from("/tmp/new-cover.jpg"))));
    assert_eq!(
        state.thumbs.get(&key),
        Some(&PathBuf::from("/tmp/new-cover.jpg")),
        "清理后重新请求应可写入新路径"
    );
    state.thumb_pending.insert(other.clone());
    assert!(state.apply_thumb_result(round, other.clone(), None));
    assert!(state.thumb_failed.contains(&other), "失败态应按需重建");
}
