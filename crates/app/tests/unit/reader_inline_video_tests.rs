//! 工单 #80 单元测试：
//! - 首图 `item.cover` 尺寸注入 + 本地文件头补尺寸兜底 + 通用 alt 图注过滤；
//! - `should_hide_duplicate_title`（X 短推文 / 长串截断 / X Articles / 普通文章）；
//! - `VideoBlockPlugin` 解析（顶层与引用块内 `<video data-ff-id>`）、旧单槽自动前置 `v0`、
//!   视频专属封面隔离、视口越界自动退回封面裁决、四阶段与实时网速文案。

use std::collections::HashSet;

use gpui_kit::component::text::markdown_ast::Node;

use super::*;
use crate::api::{InlineImage, Item, ItemKind, ItemStatus, ItemVideo};
use crate::platform::webview::{
    InlineVideoGuard, ScrollViewportProbe, VideoViewportProbe, evaluate_inline_video_guard,
};
use crate::reader_frames::probe_missing_image_dimensions;
use crate::reader_images::reserved_sizes_for_item;
use crate::ui::reader_pane::{
    IndentMap, image_caption, is_generic_image_alt, should_hide_duplicate_title,
};
use crate::video_intake::video_download_status_text;

fn base_article(id: &str, title: &str, url: Option<&str>) -> Item {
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
        site_icon: None,
        render: None,
        read: false,
        read_progress: 0.0,
        highlights: Vec::new(),
        failed_images: Vec::new(),
        failed_images_dismissed: false,
        deleted_at: None,
        quiet_doc: None,
    }
}

#[::core::prelude::v1::test]
fn cover_dimensions_and_header_probe_fill_missing_sizes() {
    let dir = std::env::temp_dir().join(format!(
        "fullfold-img-probe-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files = dir.join("files");
    std::fs::create_dir_all(&files).unwrap();
    // 写一张真实的 1200x600 PNG（旧条目里未登记到 inline_images）。
    let img = image::RgbaImage::from_pixel(1200, 600, image::Rgba([20, 40, 80, 255]));
    img.save(files.join("legacy.png")).unwrap();

    let mut item = base_article("cap_cov", "图文章", Some("https://x.com/u/status/1"));
    item.cover = Some("files/cover.jpg".to_string());
    item.width = 1600;
    item.height = 900;
    item.inline_images = vec![InlineImage {
        path: "files/inline/01.jpg".to_string(),
        width: 800,
        height: 800,
    }];

    let md = "![Image](files/cover.jpg)\n\n![](files/legacy.png)\n\n![](https://example.com/r.jpg)";
    let known: HashSet<String> = HashSet::from([
        "files/cover.jpg".to_string(),
        "files/inline/01.jpg".to_string(),
    ]);
    let probed = probe_missing_image_dimensions(md, Some(&dir), &known);
    assert_eq!(probed.get("files/legacy.png"), Some(&(1200, 600)));
    assert_eq!(probed.get("https://example.com/r.jpg"), Some(&(640, 360)));
    assert!(!probed.contains_key("files/cover.jpg"), "已登记路径跳过磁盘探测");

    let sizes = reserved_sizes_for_item(Some(&item), &probed, 700.0);
    assert_eq!(sizes.get("files/cover.jpg"), Some(&(700.0, 394.0)));
    assert_eq!(sizes.get("files/legacy.png"), Some(&(700.0, 350.0)));
    assert_eq!(sizes.get("https://example.com/r.jpg"), Some(&(640.0, 360.0)));
    assert_eq!(sizes.get("files/inline/01.jpg"), Some(&(700.0, 700.0)));

    let _ = std::fs::remove_dir_all(&dir);
}

#[::core::prelude::v1::test]
fn generic_image_alt_captions_are_suppressed_while_meaningful_ones_remain() {
    for raw in [
        "", "   ", "Image", "image", "IMG", "Photo", "picture", "图像", "图片", "封面", "视频封面",
    ] {
        assert!(is_generic_image_alt(raw), "应判定为无意义占位词: {raw:?}");
        assert_eq!(image_caption(None, raw), None, "无 title 时应隐藏灰字图注: {raw:?}");
    }
    // 有显式 title 时仍展示 title；有意义的 alt 仍展示 alt。
    assert_eq!(
        image_caption(Some("实测对比图"), "Image").as_deref(),
        Some("实测对比图")
    );
    assert_eq!(
        image_caption(None, "系统架构示意图").as_deref(),
        Some("系统架构示意图")
    );
}

#[::core::prelude::v1::test]
fn should_hide_duplicate_title_covers_x_tweets_x_articles_and_normal_articles() {
    // 1) 普通 X 短推文：标题即推文全文 → 隐藏重复大标题。
    let short_tweet = base_article(
        "cap_x1",
        "刚试了一下本地优先剪藏，首图终于零白边了！",
        Some("https://x.com/vista8/status/1900000000000000001"),
    );
    let md_short = "刚试了一下本地优先剪藏，首图终于零白边了！\n\n![Image](files/cover.jpg)";
    assert!(should_hide_duplicate_title(&short_tweet, md_short));

    // 2) X 长串首句截断带省略号 `…` / `...` → 隐藏重复大标题。
    let trunc_tweet = base_article(
        "cap_x2",
        "今天拆解了一个很隐蔽的 GPUI 排版问题，为什么缺高度时会撑出白边…",
        Some("https://twitter.com/alice/status/1900000000000000002"),
    );
    let md_trunc = "今天拆解了一个很隐蔽的 GPUI 排版问题，为什么缺高度时会撑出白边，原来是 request_layout 在 width=Auto 时锁死了原图高。";
    assert!(should_hide_duplicate_title(&trunc_tweet, md_trunc));

    // 3) X Articles 长文章：有独立标题且不与首段重复 → 必须保留大标题！
    let x_article = base_article(
        "cap_x3",
        "为什么本地优先工具正在复兴",
        Some("https://x.com/bob/status/1900000000000000003"),
    );
    let md_article = "过去十年里，云端笔记软件几乎接管了所有知识工作者的资料库，但数据主权问题越来越突出。";
    assert!(!should_hide_duplicate_title(&x_article, md_article));

    // 4) 普通站文章即使标题与首段前几字恰好相似 → 必须保留大标题！
    let normal_article = base_article(
        "cap_blog",
        "深入理解 Rust 异步运行时",
        Some("https://example.com/posts/rust-async"),
    );
    let md_blog = "深入理解 Rust 异步运行时的调度器与唤醒机制，需要从 Waker 说起。";
    assert!(!should_hide_duplicate_title(&normal_article, md_blog));
}

#[::core::prelude::v1::test]
fn video_block_parser_handles_top_level_and_blockquote_and_rejects_non_ff_tags() {
    let md = concat!(
        "前文段落。\n\n",
        "<video data-ff-id=\"v1\" poster=\"files/videos/v1.jpg\" controls></video>\n\n",
        "> 引用推文文字\n>\n> <video data-ff-id='v2' poster='files/videos/v2.jpg'></video>\n\n",
        "<video src=\"https://cdn.example.com/raw.mp4\"></video>\n\n",
        "<videoplayer data-ff-id=\"v9\"></videoplayer>\n"
    );
    let doc = markdown::to_mdast(md, &markdown::ParseOptions::gfm()).unwrap();
    let Node::Root(root) = doc else {
        panic!("expected root");
    };
    // 顶层 <video data-ff-id="v1">
    let v1 = parse_video_block_node(&root.children[1]).expect("顶层原位视频应被解析");
    assert_eq!(v1.video_id, "v1");
    assert_eq!(v1.poster_attr.as_deref(), Some("files/videos/v1.jpg"));

    // 引用块内 > <video data-ff-id='v2'>
    let Node::Blockquote(bq) = &root.children[2] else {
        panic!("expected blockquote at index 2");
    };
    let v2 = bq
        .children
        .iter()
        .find_map(parse_video_block_node)
        .expect("引用块内原位视频应被解析");
    assert_eq!(v2.video_id, "v2");
    assert_eq!(v2.poster_attr.as_deref(), Some("files/videos/v2.jpg"));

    // 无 data-ff-id 的普通 <video> 与伪标签 <videoplayer> 必须让出。
    assert!(parse_video_block_node(&root.children[3]).is_none());
    assert!(parse_video_block_node(&root.children[4]).is_none());
}

#[::core::prelude::v1::test]
fn legacy_single_slot_prepends_v0_and_preserves_highlight_offsets() {
    let mut legacy = base_article("cap_old", "旧带视频文章", Some("https://x.com/u/status/9"));
    legacy.platform = Some("x".to_string());
    legacy.video_file = Some("files/original.mp4".to_string());

    let orig = "正文第一句包含重要高亮内容。\n\n第二段。";
    let prefix = legacy_video_prefix(&legacy, orig);
    assert_eq!(prefix, "<video data-ff-id=\"v0\"></video>\n\n");

    let (display, map) = IndentMap::build_display_with_prefix(orig, false, &prefix);
    assert!(display.starts_with("<video data-ff-id=\"v0\"></video>\n\n"));
    assert!(!map.has_indent(), "视频前置不应被误判为首行缩进");
    let hl_start = orig.find("重要高亮").unwrap();
    let hl_end = hl_start + "重要高亮".len();
    let disp_range = map.to_display(hl_start..hl_end);
    assert_eq!(&display[disp_range.clone()], "重要高亮");
    assert_eq!(map.to_source(disp_range), hl_start..hl_end);

    // 已经带原位 <video data-ff-id="v1"> 的新文章绝不重复前置。
    let mut multi = base_article("cap_new", "新多视频文章", Some("https://x.com/u/status/10"));
    multi.videos = vec![ItemVideo {
        id: "v1".to_string(),
        page_url: "https://x.com/u/status/10".to_string(),
        ..Default::default()
    }];
    assert_eq!(
        legacy_video_prefix(&multi, "开场\n\n<video data-ff-id=\"v1\"></video>"),
        ""
    );
}

#[::core::prelude::v1::test]
fn viewport_guard_unloads_when_scrolled_out_or_clipped_by_toolbar() {
    let scroll = ScrollViewportProbe {
        origin: (320.0, 110.0),
        size: (740.0, 600.0),
        paint_gen: 12,
    };
    // 刚激活当帧：等待首帧绘制，不提前误卸载。
    assert_eq!(
        evaluate_inline_video_guard(VideoViewportProbe::default(), scroll, 11, 12),
        InlineVideoGuard::WaitingFirstPaint
    );
    // 激活后连过 3 帧仍未绘制（在屏外）：立即卸载。
    assert_eq!(
        evaluate_inline_video_guard(VideoViewportProbe::default(), scroll, 10, 13),
        InlineVideoGuard::UnloadOutOfBounds
    );
    // 完整落在 scroll 可视区内：允许显示。
    let visible = VideoViewportProbe {
        origin: (360.0, 150.0),
        size: (660.0, 360.0),
        scale: 2.0,
        paint_gen: 12,
    };
    assert_eq!(
        evaluate_inline_video_guard(visible, scroll, 10, 13),
        InlineVideoGuard::Visible
    );
    // 上边越出 scroll.top（即将盖住顶部工具栏）：立即卸载！
    let clipped_top = VideoViewportProbe {
        origin: (360.0, 105.0),
        ..visible
    };
    assert_eq!(
        evaluate_inline_video_guard(clipped_top, scroll, 10, 13),
        InlineVideoGuard::UnloadOutOfBounds
    );
    // 下边越出 scroll.bottom（即将盖住底部标签栏）：立即卸载！
    let clipped_bottom = VideoViewportProbe {
        origin: (360.0, 400.0),
        size: (660.0, 320.0),
        ..visible
    };
    assert_eq!(
        evaluate_inline_video_guard(clipped_bottom, scroll, 10, 13),
        InlineVideoGuard::UnloadOutOfBounds
    );
    // 本帧未绘制（scroll.paint_gen > video.paint_gen，已滚出虚拟列表）：立即卸载！
    let scrolled_out = VideoViewportProbe {
        paint_gen: 11,
        ..visible
    };
    assert_eq!(
        evaluate_inline_video_guard(scrolled_out, scroll, 10, 13),
        InlineVideoGuard::UnloadOutOfBounds
    );
}

#[::core::prelude::v1::test]
fn video_download_four_phase_and_speed_formatting() {
    assert_eq!(
        video_download_status_text("resolve", false, 0, None, None),
        "解析视频地址…"
    );
    assert_eq!(
        video_download_status_text(
            "download",
            false,
            8_808_039,
            Some(20_971_520),
            Some(6_501_171),
        ),
        "下载中 42% · 8.4/20.0 MB · 6.2 MB/s"
    );
    assert_eq!(
        video_download_status_text("finalize", false, 20_971_520, Some(20_971_520), None),
        "整理视频…"
    );
    assert_eq!(
        video_download_status_text("download", true, 1000, Some(2000), Some(500)),
        "正在取消…"
    );
}

#[::core::prelude::v1::test]
fn video_poster_isolation_and_height_clamping() {
    // 竖屏 9:16 视频夹紧到一屏 max_h = (800 - 140).clamp(240, 560) = 560。
    let portrait_h = video_block_height(720, 1280, 680.0, 800.0, None);
    assert_eq!(portrait_h, 560.0);
    // 16:9 横屏按列宽等比计算：680 * 9 / 16 = 382.5 -> 383。
    let landscape_h = video_block_height(1920, 1080, 680.0, 800.0, None);
    assert_eq!(landscape_h, 383.0);
    // 缺失宽高默认 16:9。
    assert_eq!(video_block_height(0, 0, 680.0, 800.0, None), 383.0);

    // 多视频条目视频没有 poster 时返回 None，绝不串用文章 cover。
    let dir = std::env::temp_dir().join(format!(
        "fullfold-vid-poster-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("files/videos")).unwrap();
    std::fs::write(dir.join("files/cover.jpg"), b"article cover").unwrap();
    std::fs::write(dir.join("files/videos/v1.jpg"), b"v1 poster").unwrap();

    let v1 = ItemVideo {
        id: "v1".into(),
        poster: Some("files/videos/v1.jpg".into()),
        duration_ms: 12_000,
        ..Default::default()
    };
    let v2 = ItemVideo {
        id: "v2".into(),
        poster: None,
        is_gif: true,
        ..Default::default()
    };
    assert_eq!(
        resolve_video_poster_path(Some(&dir), Some(&v1), None),
        Some(dir.join("files/videos/v1.jpg"))
    );
    assert_eq!(resolve_video_poster_path(Some(&dir), Some(&v2), None), None);
    assert_eq!(video_duration_badge(&v1).as_deref(), Some("0:12"));
    assert_eq!(video_duration_badge(&v2).as_deref(), Some("GIF"));

    let _ = std::fs::remove_dir_all(&dir);
}
