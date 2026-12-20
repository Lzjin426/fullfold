//! X 与小红书七场景共享阅读 UI 的纯逻辑单元测试。

use super::*;
use crate::api::{InlineImage, Item, ItemKind, ItemStatus};

fn sample_item(title: &str, url: Option<&str>) -> Item {
    Item {
        id: "social-1".to_string(),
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
        source_url: url.map(str::to_string),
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
        failed_images: Vec::new(),
        failed_images_dismissed: false,
        deleted_at: None,
        quiet_doc: None,
        image_notes: Vec::new(),
        video_notes: Vec::new(),
        rating: 0,
        sources: Vec::new(),
        template: None,
    }
}

#[::core::prelude::v1::test]
fn detects_x_and_xiaohongshu_excluding_x_articles() {
    let x = sample_item("t", Some("https://x.com/alice/status/123"));
    assert_eq!(detect_social_kind(&x), Some(SocialKind::X));

    let tw = sample_item("t", Some("https://mobile.twitter.com/bob/status/456"));
    assert_eq!(detect_social_kind(&tw), Some(SocialKind::X));

    let x_article = sample_item("Long post", Some("https://x.com/alice/article/789"));
    assert_eq!(detect_social_kind(&x_article), None);

    let xhs = sample_item("note", Some("https://www.xiaohongshu.com/explore/abc"));
    assert_eq!(detect_social_kind(&xhs), Some(SocialKind::Xiaohongshu));

    let xhs_short = sample_item("note", Some("https://xhslink.com/o/xyz"));
    assert_eq!(detect_social_kind(&xhs_short), Some(SocialKind::Xiaohongshu));

    let mut xhs_platform = sample_item("note", None);
    xhs_platform.platform = Some("xiaohongshu".to_string());
    assert_eq!(detect_social_kind(&xhs_platform), Some(SocialKind::Xiaohongshu));

    let other = sample_item("blog", Some("https://example.com/posts/1"));
    assert_eq!(detect_social_kind(&other), None);
}

#[::core::prelude::v1::test]
fn splits_author_and_formats_timestamp() {
    assert_eq!(
        split_social_author("Alice (@alice)"),
        ("Alice".to_string(), Some("@alice".to_string()))
    );
    assert_eq!(
        split_social_author("Bob (设计)"),
        ("Bob (设计)".to_string(), None)
    );
    assert_eq!(
        split_social_author("@solo"),
        ("@solo".to_string(), None)
    );
    assert_eq!(
        format_social_timestamp(Some("2026-04-12T18:35:00Z")).as_deref(),
        Some("2026-04-12 · 18:35")
    );
    assert_eq!(
        format_social_timestamp(Some("2026-04-12")).as_deref(),
        Some("2026-04-12")
    );
    assert_eq!(format_social_timestamp(Some("   ")), None);
}

#[::core::prelude::v1::test]
fn hides_duplicate_or_default_social_titles_only() {
    let x_dup = sample_item(
        "今天把桌面端阅读器的标题去重修好了",
        Some("https://x.com/alice/status/1"),
    );
    assert!(should_hide_social_title(
        &x_dup,
        SocialKind::X,
        "今天把桌面端阅读器的标题去重修好了。"
    ));

    let xhs_default = sample_item("小红书笔记", Some("https://www.xiaohongshu.com/explore/1"));
    assert!(should_hide_social_title(&xhs_default, SocialKind::Xiaohongshu, "随手拍"));

    let xhs_prefix = sample_item(
        "周末去了趟附近的旧书店逛了整整一下午…",
        Some("https://www.xiaohongshu.com/explore/2"),
    );
    assert!(should_hide_social_title(
        &xhs_prefix,
        SocialKind::Xiaohongshu,
        "周末去了趟附近的旧书店逛了整整一下午，淘到两本绝版画册。"
    ));

    let xhs_titled = sample_item("京都咖啡店合集", Some("https://www.xiaohongshu.com/explore/3"));
    assert!(!should_hide_social_title(
        &xhs_titled,
        SocialKind::Xiaohongshu,
        "第一家藏在鸭川旁边的巷子里。"
    ));
}

#[::core::prelude::v1::test]
fn detects_thread_and_quote_markers() {
    let thread_md = "**1 / 3**\n\n第一条。\n\n---\n\n**2 / 3**\n\n第二条。";
    assert_eq!(detect_thread_count(thread_md), Some(3));
    assert_eq!(detect_thread_count("普通短帖"), None);
    assert_eq!(detect_thread_count("**1 / 1**\n\n单条"), None);

    let quote_md = "补充一句。\n\n> **引用 Bob** · 2026-04-01\n>\n> 原帖内容";
    assert!(has_quote_block(quote_md));
    assert!(!has_quote_block("> 普通引用"));
}

#[::core::prelude::v1::test]
fn collects_media_slots_in_order_with_missing_and_fallback() {
    let mut item = sample_item("note", Some("https://www.xiaohongshu.com/explore/9"));
    item.failed_images = vec![
        "https://cdn.example.com/2.jpg".to_string(),
        "https://cdn.example.com/4.jpg".to_string(),
    ];
    let md = "正文\n\n![](images/1.jpg)\n\n![](https://cdn.example.com/2.jpg)\n\n![](images/3.jpg)\n\n![](images/1.jpg)";
    let slots = collect_social_media_slots(&item, md);
    assert_eq!(
        slots,
        vec![
            SocialMediaSlot::Local { dest: "images/1.jpg".to_string(), index: 0 },
            SocialMediaSlot::Missing { url: "https://cdn.example.com/2.jpg".to_string(), index: 1 },
            SocialMediaSlot::Local { dest: "images/3.jpg".to_string(), index: 2 },
            SocialMediaSlot::Missing { url: "https://cdn.example.com/4.jpg".to_string(), index: 3 },
        ]
    );

    let mut fallback = sample_item("note", Some("https://x.com/alice/status/2"));
    fallback.inline_images = vec![
        InlineImage { path: "images/a.png".to_string(), width: 800, height: 600 },
        InlineImage { path: "images/b.png".to_string(), width: 800, height: 600 },
    ];
    assert_eq!(collect_social_media_slots(&fallback, "无图标记").len(), 2);

    // 图集默认不顶置固定，多图留在正文流随正文一体滚动；用户按需展开。
    assert!(!social_deck_default_open(2, None));
    assert!(!social_deck_default_open(1, None));
    assert!(!social_deck_default_open(3, Some(3)));
}

#[::core::prelude::v1::test]
fn hides_only_contiguous_uncaptioned_ordered_social_body_images() {
    let item = sample_item("笔记", Some("https://www.xiaohongshu.com/explore/1"));
    // 1. Contiguous 3 images at end -> all 3 hidden when deck is visible.
    let md_contig = "正文段落\n\n![](files/img_1.jpg)\n\n![](files/img_2.jpg)\n\n![](files/img_3.jpg)\n";
    let slots = collect_social_media_slots(&item, md_contig);
    assert_eq!(hidden_social_body_image_offsets(md_contig, &slots).len(), 3);

    // 2. Contiguous 1 local + 1 failed remote -> both hidden.
    let md_miss = "正文\n\n![](files/img_1.jpg)\n\n![](https://cdn.example.com/miss.jpg)\n";
    let slots_miss = collect_social_media_slots(&item, md_miss);
    assert_eq!(hidden_social_body_image_offsets(md_miss, &slots_miss).len(), 2);

    // 3. Interleaved text -> NOT hidden (keeps interleaved layout).
    let md_inter = "第一段\n\n![](files/img_1.jpg)\n\n中间说明\n\n![](files/img_2.jpg)\n";
    let slots_inter = collect_social_media_slots(&item, md_inter);
    assert!(hidden_social_body_image_offsets(md_inter, &slots_inter).is_empty());

    // 4. Captioned image breaks contiguous run -> NOT hidden.
    let md_cap = "![京都鸭川光影](files/img_1.jpg)\n\n![](files/img_2.jpg)\n";
    let slots_cap = collect_social_media_slots(&item, md_cap);
    assert!(hidden_social_body_image_offsets(md_cap, &slots_cap).is_empty());
}


#[::core::prelude::v1::test]
fn hidden_social_dedup_includes_hidden_comment_successors() {
    use crate::ui::reader_pane::{IndentMap, hidden_blocks::hidden_image_comment};
    let item = sample_item("笔记", Some("https://www.xiaohongshu.com/explore/2"));
    let raw = "正文段落\n\n![](files/img_1.jpg)\n\n![](files/img_2.jpg)\n\n![](files/img_3.jpg)\n";
    let slots = collect_social_media_slots(&item, raw);
    assert_eq!(slots.len(), 3);
    let display_with_comments = format!(
        "正文段落\n\n![](files/img_1.jpg)\n\n{}\n\n{}\n",
        hidden_image_comment("![](files/img_2.jpg)"),
        hidden_image_comment("![](files/img_3.jpg)"),
    );
    assert_eq!(
        hidden_social_body_image_offsets(&display_with_comments, &slots).len(),
        3,
        "隐藏注释节点必须继续计入连续去重段"
    );
    let (display, _) = IndentMap::build_display(&raw, false);
    assert_eq!(hidden_social_body_image_offsets(&display, &slots).len(), 3);
}

#[::core::prelude::v1::test]
fn hides_duplicate_trailing_hashtag_paragraph_in_legacy_clips() {
    use crate::ui::reader_pane::IndentMap;
    let legacy = "正文第一段\n\n#论坛体 #社会新闻 ##新闻\n\n#论坛体 #社会新闻 #新闻\n";
    let (display, _) = IndentMap::build_display(legacy, false);
    assert!(display.contains("<!--ff-dup-tags-->"), "重复末行话题应隐藏：{display}");
    assert_eq!(display.matches("#论坛体").count(), 1, "只保留一段话题：{display}");
}
