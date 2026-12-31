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
        source_open_url: None,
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
        is_live_photo: false,
        live_photo_video: None,
        chat: None,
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
fn detects_jike_and_telegram_short_post_styles() {
    let jike = sample_item("t", Some("https://m.okjike.com/originalPosts/647dc4dc9bf20065766d2fba"));
    assert_eq!(detect_social_kind_in(&jike, "短帖正文"), Some(SocialKind::Jike));
    assert_eq!(detect_social_kind(&jike), Some(SocialKind::Jike));
    assert!(should_hide_social_title(&jike, SocialKind::Jike, "短帖正文"));

    let jike_article = sample_item("长文标题", Some("https://m.okjike.com/originalPosts/6b11374c"));
    let long_md = "<!--fullfold-jike-article-->

## 小节

正文";
    assert_eq!(detect_social_kind_in(&jike_article, long_md), None);

    let tg = sample_item("首句", Some("https://t.me/telegram/441"));
    assert_eq!(detect_social_kind_in(&tg, "消息正文"), Some(SocialKind::Telegram));
    assert!(should_hide_social_title(&tg, SocialKind::Telegram, "消息正文"));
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
}

#[::core::prelude::v1::test]
fn social_deck_marker_only_for_social_multi_image() {
    let md = "正文\n\n![](files/a.jpg)\n\n![](files/b.jpg)\n";
    let head_marker = crate::ui::reader_pane::head_block::READER_HEAD_MARKER;
    let xhs = sample_item("note", Some("https://www.xiaohongshu.com/explore/1"));
    let (display, _, toc) = crate::AppView::build_reader_display(Some(&xhs), md, false);
    assert!(display.starts_with(head_marker), "{display}");
    assert!(
        display[head_marker.len()..].starts_with(SOCIAL_DECK_MARKER),
        "头部占位块之后紧跟图集占位注释：{display}"
    );
    assert!(toc.is_empty());
    assert!(super::super::social_deck::is_social_deck_comment(SOCIAL_DECK_COMMENT));
    let parsed = markdown::to_mdast(&display, &markdown::ParseOptions::gfm()).unwrap();
    let gpui_kit::component::text::markdown_ast::Node::Root(root) = parsed else {
        panic!("display 应为 Root");
    };
    assert!(
        matches!(
            root.children.first(),
            Some(gpui_kit::component::text::markdown_ast::Node::Html(html))
                if crate::ui::reader_pane::head_block::is_reader_head_comment(&html.value)
        ),
        "文章头部占位注释必须是正文滚动流首个可认领的 HTML 块"
    );
    assert!(
        matches!(
            root.children.get(1),
            Some(gpui_kit::component::text::markdown_ast::Node::Html(html))
                if super::super::social_deck::is_social_deck_comment(&html.value)
        ),
        "图集占位注释必须是正文滚动流第二个可认领的 HTML 块"
    );

    let x = sample_item("tweet", Some("https://x.com/alice/status/123"));
    let (x_display, _, _) = crate::AppView::build_reader_display(Some(&x), md, false);
    assert!(
        x_display.starts_with(&format!("{head_marker}{SOCIAL_DECK_MARKER}")),
        "{x_display}"
    );

    let single = "正文\n\n![](files/a.jpg)\n";
    let (single_display, _, _) =
        crate::AppView::build_reader_display(Some(&xhs), single, false);
    assert!(single_display.starts_with(head_marker));
    assert!(!single_display.contains(SOCIAL_DECK_COMMENT), "{single_display}");

    let other = sample_item("blog", Some("https://example.com/posts/1"));
    let (other_display, _, _) =
        crate::AppView::build_reader_display(Some(&other), md, false);
    assert!(other_display.starts_with(head_marker));
    assert!(!other_display.contains(SOCIAL_DECK_COMMENT), "{other_display}");
}

#[::core::prelude::v1::test]
fn social_deck_marker_keeps_highlight_dedup_and_toc_offsets_exact() {
    let item = sample_item("笔记", Some("https://www.xiaohongshu.com/explore/77"));
    let md = concat!(
        "# 标题\n\n",
        "第一段前文有一处高亮。\n\n",
        "![](files/img_1.jpg)\n\n",
        "![](files/img_2.jpg)\n\n",
        "中间段落也有高亮。\n\n",
        "## 第二节\n\n",
        "结尾段落保留高亮。\n",
    );
    let slots = collect_social_media_slots(&item, md);
    assert_eq!(slots.len(), 2);
    for indent in [false, true] {
        let head_marker = crate::ui::reader_pane::head_block::READER_HEAD_MARKER;
        let (display, map, toc) = crate::AppView::build_reader_display(Some(&item), md, indent);
        assert!(display.starts_with(head_marker), "indent={indent}");
        assert!(
            display[head_marker.len()..].starts_with(SOCIAL_DECK_MARKER),
            "indent={indent}"
        );
        assert_eq!(display.matches("![](files/img_1.jpg)").count(), 1);
        assert_eq!(display.matches("![](files/img_2.jpg)").count(), 1);
        // 块 0 为文章头部占位、块 1 为图集占位，目录 block_ix 与 TextView 块序严格一致。
        assert_eq!(toc.len(), 2);
        assert_eq!(toc[0].block_ix, 2, "indent={indent}");
        assert!(toc[1].block_ix > toc[0].block_ix);
        for needle in ["第一段前文有一处高亮", "中间段落也有高亮", "结尾段落保留高亮"] {
            let start = md.find(needle).unwrap();
            let src = start..start + needle.len();
            let disp = map.to_display(src.clone());
            assert_eq!(&display[disp.clone()], needle, "indent={indent} needle={needle}");
            assert_eq!(map.to_source(disp), src, "indent={indent} needle={needle}");
        }
        assert_eq!(
            map.to_source(0..crate::ui::reader_pane::head_block::READER_HEAD_COMMENT.len()),
            0..0,
            "头部占位标记自身映射回原文起点，不产生偏移"
        );
        let deck_start = display.find(SOCIAL_DECK_COMMENT).unwrap();
        assert_eq!(
            map.to_source(deck_start..deck_start + SOCIAL_DECK_COMMENT.len()),
            0..0,
            "图集占位标记自身映射回原文起点，不产生偏移"
        );
        let hidden = hidden_social_body_image_offsets(&display, &slots);
        assert_eq!(hidden.len(), 2, "display 中连续同序图片段落必须被去重隐藏");
        for offset in hidden {
            assert_eq!(display.get(offset..offset + 2), Some("!["), "display={display}");
        }
        let mut clip = ClipReaderState::loading("social-1".to_string());
        clip.item = Some(item.clone());
        clip.markdown = Some(md.to_string());
        clip.display_markdown = Some(display.clone());
        let tail_offset = display.find("结尾段落").unwrap();
        assert!(!should_hide_social_body_image(&clip, tail_offset));
        for offset in hidden_social_body_image_offsets(&display, &slots) {
            assert!(should_hide_social_body_image(&clip, offset));
        }
    }
}

#[::core::prelude::v1::test]
fn social_deck_nav_and_thumbnail_update_social_media_ix() {
    let mut clip = ClipReaderState::loading("social-1".to_string());
    assert_eq!(clip.social_media_ix, 0);
    assert_eq!(SocialDeckNav::Next.apply(&mut clip, 4), 1);
    assert_eq!(clip.social_media_ix, 1);
    assert_eq!(SocialDeckNav::Next.apply(&mut clip, 4), 2);
    assert_eq!(clip.social_media_ix, 2);
    assert_eq!(SocialDeckNav::Prev.apply(&mut clip, 4), 1);
    assert_eq!(clip.social_media_ix, 1);
    assert_eq!(SocialDeckNav::Select(3).apply(&mut clip, 4), 3);
    assert_eq!(clip.social_media_ix, 3);
    // 右箭头到末尾饱和；点选缩略图越界夹紧；空槽位归零。
    assert_eq!(SocialDeckNav::Next.apply(&mut clip, 4), 3);
    assert_eq!(SocialDeckNav::Select(99).apply(&mut clip, 4), 3);
    assert_eq!(SocialDeckNav::Prev.apply(&mut clip, 4), 2);
    assert_eq!(SocialDeckNav::Prev.apply(&mut clip, 4), 1);
    assert_eq!(SocialDeckNav::Next.apply(&mut clip, 0), 0);
    assert_eq!(clip.social_media_ix, 0);
}

#[::core::prelude::v1::test]
fn social_stage_click_allows_animated_images() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("item");
    std::fs::create_dir_all(dir.join("files")).unwrap();
    let gif = dir.join("files/loop.gif");
    std::fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    let png = dir.join("files/still.png");
    std::fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
    let resolver = crate::reader_images::ReaderImageResolver::new(
        Some(dir),
        std::collections::HashMap::new(),
    );
    let deck = super::super::social_deck::social_stage_click_path;
    assert_eq!(deck(&resolver, "files/loop.gif"), Some(gif));
    assert_eq!(deck(&resolver, "files/still.png"), Some(png));
    assert!(super::super::social_deck::social_slot_is_animated(
        &resolver,
        "files/loop.gif"
    ));
    assert!(!super::super::social_deck::social_slot_is_animated(
        &resolver,
        "files/still.png"
    ));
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
fn social_media_slots_exclude_quote_and_link_card_images() {
    let x = sample_item("quote", Some("https://x.com/alice/status/10"));
    let md_one = concat!(
        "主帖正文\n\n",
        "![](files/main_1.jpg)\n\n",
        "> **引用 Bob (@bob)** · 2026-04-01\n>\n> 引用文字\n>\n> ![](files/quoted_1.jpg)\n",
    );
    let slots_one = collect_social_media_slots(&x, md_one);
    assert_eq!(
        slots_one,
        vec![SocialMediaSlot::Local {
            dest: "files/main_1.jpg".to_string(),
            index: 0,
        }]
    );
    let (display_one, _, _) = crate::AppView::build_reader_display(Some(&x), md_one, false);
    assert!(
        !display_one.contains(SOCIAL_DECK_COMMENT),
        "主帖 1 图 + 引用 1 图不得生成错误轮播：{display_one}"
    );

    let md_two = concat!(
        "主帖正文\n\n",
        "![](files/main_1.jpg)\n\n",
        "![](files/main_2.jpg)\n\n",
        "> **引用 Bob (@bob)** · 2026-04-01\n>\n> 引用文字\n>\n> ![](files/quoted_1.jpg)\n",
    );
    let slots_two = collect_social_media_slots(&x, md_two);
    assert_eq!(
        slots_two,
        vec![
            SocialMediaSlot::Local {
                dest: "files/main_1.jpg".to_string(),
                index: 0,
            },
            SocialMediaSlot::Local {
                dest: "files/main_2.jpg".to_string(),
                index: 1,
            },
        ],
        "图集只能包含主帖 2 图，引用图留在引用原位"
    );
    let (display_two, _, _) = crate::AppView::build_reader_display(Some(&x), md_two, false);
    let head_marker = crate::ui::reader_pane::head_block::READER_HEAD_MARKER;
    assert!(display_two.starts_with(&format!("{head_marker}{SOCIAL_DECK_MARKER}")));
    let hidden = hidden_social_body_image_offsets(&display_two, &slots_two);
    assert_eq!(hidden.len(), 2);
    let quote_off = display_two.find("![](files/quoted_1.jpg)").unwrap();
    assert!(!hidden.contains(&quote_off), "引用图片不得被图集去重隐藏");
    assert_eq!(display_two.matches("![](files/quoted_1.jpg)").count(), 1);

    let mut x_failed = x.clone();
    x_failed.failed_images = vec!["https://cdn.example.com/quoted.jpg".to_string()];
    let md_quote_failed = concat!(
        "主帖正文\n\n",
        "![](files/main_1.jpg)\n\n",
        "> **引用 Bob (@bob)** · 2026-04-01\n>\n> ![](https://cdn.example.com/quoted.jpg)\n",
    );
    assert_eq!(
        collect_social_media_slots(&x_failed, md_quote_failed).len(),
        1,
        "引用块里的失败远程图不得从 failed_images 回灌成图集槽位"
    );

    let md_card = concat!(
        "主帖正文\n\n",
        "![](files/main_1.jpg)\n\n",
        "![](files/main_2.jpg)\n\n",
        "> **anoma.ly**\n",
        "> **[Darkline — PDFs, handled.](https://anoma.ly/)**\n",
        "> [![preview](files/card.jpg)](https://anoma.ly/)\n",
    );
    let slots_card = collect_social_media_slots(&x, md_card);
    assert_eq!(slots_card.len(), 2, "外链卡片图不得并入主帖图集");

    let md_linked = concat!(
        "主帖正文\n\n",
        "[![card](files/card.jpg)](https://example.com)\n\n",
        "![](files/main_1.jpg)\n\n",
        "![](files/main_2.jpg)\n",
    );
    let slots_linked = collect_social_media_slots(&x, md_linked);
    assert_eq!(slots_linked.len(), 2, "顶层外链包装图同样不并入图集");
    assert!(matches!(
        &slots_linked[0],
        SocialMediaSlot::Local { dest, .. } if dest == "files/main_1.jpg"
    ));
}

#[::core::prelude::v1::test]
fn image_focus_targets_social_deck_slot_or_display_block() {
    use crate::ui::reader_pane::image_focus::{resolve_image_focus_target, ImageFocusTarget};
    let x = sample_item("quote", Some("https://x.com/alice/status/11"));
    let md = concat!(
        "主帖正文\n\n",
        "![](files/main_1.jpg)\n\n",
        "![](files/main_2.jpg)\n\n",
        "> **引用 Bob (@bob)** · 2026-04-01\n>\n> ![](files/quoted_1.jpg)\n",
    );
    let (display, _, _) = crate::AppView::build_reader_display(Some(&x), md, false);
    let head_marker = crate::ui::reader_pane::head_block::READER_HEAD_MARKER;
    assert!(display.starts_with(&format!("{head_marker}{SOCIAL_DECK_MARKER}")));
    assert_eq!(
        resolve_image_focus_target(Some(&x), md, &display, "files/main_1.jpg"),
        Some(ImageFocusTarget::DeckSlot { index: 0, count: 2 })
    );
    assert_eq!(
        resolve_image_focus_target(Some(&x), md, &display, "files/%6dain_1.jpg"),
        Some(ImageFocusTarget::DeckSlot { index: 0, count: 2 }),
        "百分号编码目标也应命中图集槽位"
    );
    assert_eq!(
        resolve_image_focus_target(Some(&x), md, &display, "files/main_2.jpg"),
        Some(ImageFocusTarget::DeckSlot { index: 1, count: 2 })
    );
    assert_eq!(
        resolve_image_focus_target(Some(&x), md, &display, "files/quoted_1.jpg"),
        Some(ImageFocusTarget::Block(5)),
        "引用图非图集槽位：按 display_markdown 含头部与图集领首块后的实际块下标定位"
    );

    let other = sample_item("blog", Some("https://example.com/posts/1"));
    let (other_display, _, _) = crate::AppView::build_reader_display(Some(&other), md, false);
    assert_eq!(
        resolve_image_focus_target(Some(&other), md, &other_display, "files/quoted_1.jpg"),
        Some(ImageFocusTarget::Block(4))
    );

    let md_one = "主帖\n\n![](files/main_1.jpg)\n\n> **引用**\n>\n> ![](files/quoted_1.jpg)\n";
    let (display_one, _, _) = crate::AppView::build_reader_display(Some(&x), md_one, false);
    assert!(!display_one.contains(SOCIAL_DECK_COMMENT));
    assert_eq!(
        resolve_image_focus_target(Some(&x), md_one, &display_one, "files/main_1.jpg"),
        Some(ImageFocusTarget::Block(2)),
        "单图无图集时按头部占位块之后的正文块下标定位"
    );
}

#[::core::prelude::v1::test]
fn hidden_social_dedup_uses_display_markdown_without_image_comments() {
    use crate::ui::reader_pane::IndentMap;
    let item = sample_item("笔记", Some("https://www.xiaohongshu.com/explore/2"));
    let raw = "正文段落\n\n![](files/img_1.jpg)\n\n![](files/img_2.jpg)\n\n![](files/img_3.jpg)\n";
    let slots = collect_social_media_slots(&item, raw);
    assert_eq!(slots.len(), 3);
    let (display, _) = IndentMap::build_display(&raw, false);
    assert!(!display.contains("<!--fullfold-hidden-image:"));
    assert_eq!(hidden_social_body_image_offsets(&display, &slots).len(), 3);
    let (display_indent, _) = IndentMap::build_display(&raw, true);
    assert_eq!(hidden_social_body_image_offsets(&display_indent, &slots).len(), 3);
}

#[::core::prelude::v1::test]
fn hides_duplicate_trailing_hashtag_paragraph_in_legacy_clips() {
    use crate::ui::reader_pane::IndentMap;
    let legacy = "正文第一段\n\n#论坛体 #社会新闻 ##新闻\n\n#论坛体 #社会新闻 #新闻\n";
    let (display, _) = IndentMap::build_display(legacy, false);
    assert!(display.contains("<!--ff-dup-tags-->"), "重复末行话题应隐藏：{display}");
    assert_eq!(display.matches("#论坛体").count(), 1, "只保留一段话题：{display}");
}

#[::core::prelude::v1::test]
fn article_head_meta_parts_and_title_px_scale() {
    use super::super::article_head::{article_meta_parts, article_title_px};
    let mut item = sample_item("一篇普通文章", Some("https://example.com/posts/1"));
    item.author = Some("  Alice  ".into());
    item.published_at = Some("2026-04-01T12:34:56Z".into());
    item.reading_min = 8;
    let (author, date, time) = article_meta_parts(&item);
    assert_eq!(author.as_deref(), Some("Alice"));
    assert_eq!(date.as_deref(), Some("2026-04-01"));
    assert!(time.is_some(), "有阅读时长应展示时长尾项");

    // 缺作者/日期/来源时仍返回空段而不是 panic 或伪造占位。
    let mut bare = sample_item("无元信息", None);
    bare.author = Some("   ".into());
    bare.published_at = None;
    bare.reading_min = 0;
    assert_eq!(article_meta_parts(&bare), (None, None, None));

    // 标题字号随正文缩放并夹在 24–30。
    assert_eq!(article_title_px(15.0), 29.0);
    assert_eq!(article_title_px(13.0), 25.0);
    assert_eq!(article_title_px(22.0), 30.0);
}

#[::core::prelude::v1::test]
fn reader_header_plan_localizes_annotations_pill_and_anchors_tooltips() {
    use super::super::header_layout::{
        annotation_pill_width, plan_reader_header, AnnotationToggleMode, ReaderHeaderInput,
    };
    let tools = [
        "rp:find",
        "rp:typo",
        "rp:annotations",
        "rp:archive",
        "rp:more",
        "rp:inspector",
    ];
    // 英文胶囊文案更长：宽度估算必须按实际本地化文案计算，不能用固定中文字数。
    let zh_w = annotation_pill_width("标注 (3)");
    let en_w = annotation_pill_width("Highlights (3)");
    assert!(zh_w > 50.0, "中文胶囊估算 {zh_w}");
    assert!(en_w > zh_w + 30.0, "英文胶囊应明显更宽：{zh_w} vs {en_w}");

    let input = |pane_w: f32, label: &'static str| ReaderHeaderInput {
        pane_w,
        focus_mac: false,
        controls_avoid: 0.0,
        tools: &tools,
        annotations_label: label,
        clean_label: "Clean",
        snapshot_label: "Snapshot",
        translate_label: None,
        show_view_toggle: false,
        has_update_badge: false,
    };
    let zh_plan = plan_reader_header(&input(1200.0, "标注 (3)"));
    let en_plan = plan_reader_header(&input(1200.0, "Highlights (3)"));
    assert_eq!(zh_plan.annotation_mode, AnnotationToggleMode::Text);
    assert_eq!(en_plan.annotation_mode, AnnotationToggleMode::Text);
    assert_eq!(zh_plan.annotation_w, zh_w);
    assert_eq!(en_plan.annotation_w, en_w);
    assert!(zh_plan.total_w <= 1200.0 && en_plan.total_w <= 1200.0);
    assert_eq!(en_plan.total_w - zh_plan.total_w, en_w - zh_w);

    // 最右侧按钮不受标注胶囊额外宽度影响；左侧按钮的锚点按同源槽宽累加。
    let inspector = en_plan.tooltip_offset(&tools, "rp:inspector", 0.0);
    assert_eq!(inspector, en_plan.pad_r_base);
    let expected_find = en_plan.pad_r_base
        + (en_plan.slot_width("rp:typo") + en_plan.gap)
        + (en_w + en_plan.gap)
        + (en_plan.slot_width("rp:archive") + en_plan.gap)
        + (en_plan.slot_width("rp:more") + en_plan.gap)
        + (en_plan.slot_width("rp:inspector") + en_plan.gap);
    let find = en_plan.tooltip_offset(&tools, "rp:find", 0.0);
    assert_eq!(find, expected_find);
    let zh_find = zh_plan.tooltip_offset(&tools, "rp:find", 0.0);
    assert!(find - zh_find > 20.0, "英文胶囊槽位更宽，左侧提示锚点应同步右移");
}

#[::core::prelude::v1::test]
fn article_media_dests_follow_x_deck_order_and_skip_missing() {
    let mut item = sample_item("tweet", Some("https://x.com/alice/status/321"));
    item.failed_images = vec!["https://cdn.example.com/2.jpg".into()];
    let md = concat!(
        "正文\n\n",
        "![](files/inline/a.jpg)\n\n",
        "![](https://cdn.example.com/2.jpg)\n\n",
        "![](files/inline/b.jpg)\n\n",
        "> ![](files/inline/quote.jpg)\n\n",
        "![](files/inline/a.jpg)"
    );
    // 图集本地槽位按原序在前，缺失远程占位跳过、重复目标去重；图集外正文图随后补入。
    assert_eq!(
        article_media_dests(&item, md),
        vec![
            "files/inline/a.jpg".to_string(),
            "files/inline/b.jpg".to_string(),
            "files/inline/quote.jpg".to_string(),
        ]
    );
}

#[::core::prelude::v1::test]
fn article_media_dests_fall_back_to_inline_images_without_markdown_images() {
    let mut item = sample_item("tweet", Some("https://x.com/alice/status/322"));
    item.inline_images = vec![
        InlineImage { path: "files/a.png".into(), width: 800, height: 600 },
        InlineImage { path: "files/b.png".into(), width: 800, height: 600 },
    ];
    assert_eq!(
        article_media_dests(&item, "纯文字正文"),
        vec!["files/a.png".to_string(), "files/b.png".to_string()]
    );
}

#[::core::prelude::v1::test]
fn article_media_dests_keep_regular_article_markdown_order() {
    let item = sample_item("blog", Some("https://example.com/posts/1"));
    let md = "段落 ![一](files/inline/a.jpg)\n\n![](https://example.com/remote.jpg)\n\n![](files/inline/b.jpg)";
    assert_eq!(
        article_media_dests(&item, md),
        vec!["files/inline/a.jpg".to_string(), "files/inline/b.jpg".to_string()]
    );
    let single = sample_item("tweet", Some("https://x.com/alice/status/323"));
    assert_eq!(
        article_media_dests(&single, "![](files/only.jpg)"),
        vec!["files/only.jpg".to_string()]
    );
}

#[::core::prelude::v1::test]
fn social_stage_plan_long_image_top_preview_expand_and_regular_unchanged() {
    use super::super::social_deck::{
        SocialStageKind, social_stage_height, social_stage_plan,
    };

    let stage_h = social_stage_height(700.0);
    assert_eq!(stage_h, 360.0);

    // 横图、方图、3:4 / 2:3 常规竖图与无尺寸槽位保持旧 Contain 舞台（普通图无回归）。
    for dims in [(1600, 900), (800, 800), (1080, 1440), (1080, 1620)] {
        let plan = social_stage_plan(700.0, stage_h, Some(dims), false);
        assert_eq!(plan.kind, SocialStageKind::Contain, "{dims:?}");
        assert_eq!(plan.height, 360.0, "{dims:?}");
        assert!(!plan.is_long(), "{dims:?}");
        assert!(!plan.top_aligned(), "{dims:?}");
        // 普通图即使残留展开标记也仍走 Contain。
        assert_eq!(
            social_stage_plan(700.0, stage_h, Some(dims), true).kind,
            SocialStageKind::Contain
        );
    }
    assert_eq!(
        social_stage_plan(700.0, stage_h, None, true).kind,
        SocialStageKind::Contain
    );

    // 极端竖长图 1080×3920：收起态按正文宽 700 等比（高 2541），从图顶只显示 360 预览。
    let collapsed = social_stage_plan(700.0, stage_h, Some((1080, 3920)), false);
    assert_eq!(collapsed.kind, SocialStageKind::LongCollapsed);
    assert!(collapsed.top_aligned());
    assert_eq!(collapsed.image_width, 700.0);
    assert_eq!(collapsed.image_height, 2541.0);
    assert_eq!(collapsed.height, 360.0);
    assert!(collapsed.image_height > collapsed.height);

    // 展开态显示全长（舞台高度 = 等比完整高度），宽度不变，仍随正文滚动。
    let expanded = social_stage_plan(700.0, stage_h, Some((1080, 3920)), true);
    assert_eq!(expanded.kind, SocialStageKind::LongExpanded);
    assert!(expanded.expanded());
    assert!(expanded.top_aligned());
    assert_eq!(expanded.image_width, 700.0);
    assert_eq!(expanded.image_height, collapsed.image_height);
    assert_eq!(expanded.height, collapsed.image_height);

    // 窄窗（内容列 300 → 舞台 220）同样宽度优先、从顶预览，展开为 1200 全长。
    let narrow_stage = social_stage_height(300.0);
    assert_eq!(narrow_stage, 220.0);
    let narrow = social_stage_plan(300.0, narrow_stage, Some((900, 3600)), false);
    assert_eq!(narrow.kind, SocialStageKind::LongCollapsed);
    assert_eq!(narrow.image_width, 300.0);
    assert_eq!(narrow.image_height, 1200.0);
    assert_eq!(narrow.height, 220.0);
    let narrow_expanded = social_stage_plan(300.0, narrow_stage, Some((900, 3600)), true);
    assert_eq!(narrow_expanded.height, 1200.0);
}

#[::core::prelude::v1::test]
fn social_slot_dimensions_reads_probe_inline_cover_and_rejects_empty() {
    use std::collections::HashMap;
    use super::super::social_deck::social_slot_dimensions;

    let mut item = sample_item("笔记", Some("https://www.xiaohongshu.com/explore/88"));
    item.inline_images = vec![InlineImage {
        path: "files/a.png".into(),
        width: 800,
        height: 1200,
    }];
    item.cover = Some("files/cover.png".into());
    item.width = 100;
    item.height = 300;
    let mut dims = HashMap::new();
    dims.insert("files/probe.png".to_string(), (1080, 3920));
    dims.insert("files/zero.png".to_string(), (0, 0));

    assert_eq!(
        social_slot_dimensions(Some(&item), &dims, "files/probe.png"),
        Some((1080, 3920))
    );
    assert_eq!(
        social_slot_dimensions(Some(&item), &dims, "files/a.png"),
        Some((800, 1200))
    );
    assert_eq!(
        social_slot_dimensions(Some(&item), &dims, "files/cover.png"),
        Some((100, 300))
    );
    assert_eq!(social_slot_dimensions(Some(&item), &dims, "files/missing.png"), None);
    assert_eq!(social_slot_dimensions(Some(&item), &dims, "files/zero.png"), None);
}

#[::core::prelude::v1::test]
fn social_deck_expansion_resets_on_switch_and_collapse_requests_scroll_top() {
    use super::super::social_deck::social_deck_block_index;

    let mut clip = ClipReaderState::loading("social-1".to_string());
    assert!(!clip.social_deck_expanded);
    // 展开不要求滚动；重复展开幂等。
    assert!(!clip.set_social_deck_expanded(true));
    assert!(clip.social_deck_expanded);
    assert!(!clip.set_social_deck_expanded(true));
    assert!(clip.social_deck_expanded);
    // 收起重置展开态并要求滚回图顶；重复收起不重复触发。
    assert!(clip.set_social_deck_expanded(false));
    assert!(!clip.social_deck_expanded);
    assert!(!clip.set_social_deck_expanded(false));

    // 实际切图（下一张 / 选别的缩略图）复位展开态，新图从顶部预览开始。
    assert!(!clip.set_social_deck_expanded(true));
    assert_eq!(SocialDeckNav::Next.apply(&mut clip, 4), 1);
    assert!(!clip.social_deck_expanded, "切到下一张必须复位展开态");
    clip.social_deck_expanded = true;
    assert_eq!(SocialDeckNav::Select(1).apply(&mut clip, 4), 1);
    assert!(clip.social_deck_expanded, "重复点选当前图不丢展开态");
    assert_eq!(SocialDeckNav::Select(3).apply(&mut clip, 4), 3);
    assert!(!clip.social_deck_expanded, "选到其他图必须复位展开态");
    clip.social_deck_expanded = true;
    assert_eq!(SocialDeckNav::Next.apply(&mut clip, 4), 3);
    assert!(clip.social_deck_expanded, "末张继续下一张未切图，不复位");
    clip.social_deck_expanded = true;
    assert_eq!(SocialDeckNav::Select(99).apply(&mut clip, 4), 3);
    assert!(clip.social_deck_expanded, "越界夹紧到当前图，不复位");

    // 图集块号与 layout/image_focus 同源：有头部块时是块 1；无头部/无条目为块 0。
    let article = sample_item("笔记", Some("https://www.xiaohongshu.com/explore/89"));
    assert_eq!(social_deck_block_index(Some(&article)), 1);
    assert_eq!(social_deck_block_index(None), 0);
    let mut image_item = article;
    image_item.kind = ItemKind::Image;
    assert_eq!(social_deck_block_index(Some(&image_item)), 0);
}

#[::core::prelude::v1::test]
fn x_post_quote_avatar_is_neither_a_lightbox_image_nor_a_deck_slot() {
    let item = sample_item("tweet", Some("https://x.com/alice/status/321"));
    let md = concat!(
        "正文\n\n",
        "> **引用 Bob (@bob)** · 2026-12-26 <!--fullfold-quote-avatar:files/quote-avatar-1.png-->\n",
        ">\n> 引用正文\n>\n> ![](files/inline/quote.jpg)"
    );
    assert!(collect_social_media_slots(&item, md).is_empty());
    assert_eq!(article_media_dests(&item, md), vec!["files/inline/quote.jpg"]);
}

#[::core::prelude::v1::test]
fn marked_x_status_article_keeps_images_in_the_body() {
    use crate::ui::reader_pane::image_focus::{ImageFocusTarget, resolve_image_focus_target};

    let item = sample_item("独立长文", Some("https://x.com/alice/status/123"));
    let body = "首段\n\n![](files/a.jpg)\n\n![](files/b.jpg)\n\n末段";
    assert_eq!(social_deck_marker(&item, body), SOCIAL_DECK_MARKER);
    let md = format!("<!--fullfold-x-article-->\n\n{body}");
    let (display, _, _) = crate::AppView::build_reader_display(Some(&item), &md, false);
    assert!(!display.contains(SOCIAL_DECK_COMMENT));
    assert!(social_local_dests(&item, &md).is_empty());
    assert_eq!(article_media_dests(&item, &md), ["files/a.jpg", "files/b.jpg"]);

    let mut clip = ClipReaderState::loading(item.id.clone());
    clip.item = Some(item.clone());
    clip.markdown = Some(md.clone());
    clip.display_markdown = Some(display.clone());
    for dest in ["files/a.jpg", "files/b.jpg"] {
        let offset = display.find(&format!("![]({dest})")).unwrap();
        assert!(!should_hide_social_body_image(&clip, offset));
        assert!(matches!(
            resolve_image_focus_target(Some(&item), &md, &display, dest),
            Some(ImageFocusTarget::Block(_))
        ));
    }
}

#[::core::prelude::v1::test]
fn avatar_cache_paths_targets_main_and_quote_avatars_only() {
    let mut item = sample_item("tweet", Some("https://x.com/alice/status/123"));
    item.author_avatar = Some("files/avatar.png".to_string());
    let base = std::env::temp_dir().join(format!(
        "fullfold_avatar_cache_paths_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let md = concat!(
        "正文

",
        "> **引用 Bob** <!--fullfold-quote-avatar:files/quote-avatar-1.png-->
",
        "> **引用 Carol** <!--fullfold-quote-avatar:files/quote-avatar-1.png-->
",
        "> **引用 Dave** <!--fullfold-quote-avatar:files/quote-avatar-2.png-->
",
        "<!--fullfold-quote-avatar:files/avatar.png-->
",
        "<!--fullfold-quote-avatar:../escape.png-->
",
        "<!--fullfold-quote-avatar:files/inline/not-avatar.jpg-->
",
        "<!--fullfold-quote-avatar:files/quote-avatar-x.png-->
"
    );
    let paths = avatar_cache_paths(Some(&item), Some(&base), Some(md));
    let want_main = base.join("files/avatar.png");
    let want_q1 = base.join("files/quote-avatar-1.png");
    let want_q2 = base.join("files/quote-avatar-2.png");
    assert!(paths.contains(&want_main), "必须包含主头像路径：{paths:?}");
    assert_eq!(
        paths.iter().filter(|path| **path == want_q1).count(),
        1,
        "同一引用头像标记只登记一次"
    );
    assert!(paths.contains(&want_q2));
    assert!(
        paths.iter().all(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name == "avatar.png" || name.starts_with("quote-avatar-")
        }),
        "只能失效头像相关文件：{paths:?}"
    );
    assert!(avatar_cache_paths(None, None, Some(md)).is_empty());
    assert_eq!(avatar_cache_paths(None, Some(&base), None).len(), 1);
    let _ = std::fs::remove_dir_all(&base);
}
