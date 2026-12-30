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
    InlineVideoGuard, ScrollViewportProbe, VideoPage, VideoViewportProbe,
    evaluate_inline_video_guard, inline_video_needs_followup_frame, parse_video_progress_message,
    player_html,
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
        chat: None,
    }
}

#[::core::prelude::v1::test]
fn cover_dimensions_and_header_probe_fill_missing_sizes() {
    let dir = std::env::temp_dir().join(format!("fullfold-img-probe-{}", std::process::id()));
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
    assert!(
        !probed.contains_key("files/cover.jpg"),
        "已登记路径跳过磁盘探测"
    );

    let sizes = reserved_sizes_for_item(Some(&item), &probed, 700.0);
    assert_eq!(sizes.get("files/cover.jpg"), Some(&(700.0, 394.0)));
    assert_eq!(sizes.get("files/legacy.png"), Some(&(700.0, 350.0)));
    assert_eq!(
        sizes.get("https://example.com/r.jpg"),
        Some(&(640.0, 360.0))
    );
    assert_eq!(sizes.get("files/inline/01.jpg"), Some(&(700.0, 700.0)));

    let _ = std::fs::remove_dir_all(&dir);
}

#[::core::prelude::v1::test]
fn generic_image_alt_captions_are_suppressed_while_meaningful_ones_remain() {
    for raw in [
        "",
        "   ",
        "Image",
        "image",
        "IMG",
        "Photo",
        "picture",
        "图像",
        "图片",
        "封面",
        "视频封面",
    ] {
        assert!(is_generic_image_alt(raw), "应判定为无意义占位词: {raw:?}");
        assert_eq!(
            image_caption(None, raw),
            None,
            "无 title 时应隐藏灰字图注: {raw:?}"
        );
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
    let md_article =
        "过去十年里，云端笔记软件几乎接管了所有知识工作者的资料库，但数据主权问题越来越突出。";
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
fn inline_video_scroll_reaches_reader_except_in_lightbox() {
    use crate::ui::video::inline_chrome::video_bar_stops_scroll;

    assert!(
        !video_bar_stops_scroll(false),
        "原位视频滚轮应继续传给正文 reader"
    );
    assert!(video_bar_stops_scroll(true), "灯箱内继续锁定滚轮事件");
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
fn viewport_guard_keeps_playing_and_clips_instead_of_unloading_on_scroll() {
    let scroll = ScrollViewportProbe {
        origin: (320.0, 110.0),
        size: (740.0, 600.0),
        scale: 2.0,
        paint_gen: 12,
    };
    // 刚激活当帧：等待首帧绘制，不提前误判。
    assert_eq!(
        evaluate_inline_video_guard(VideoViewportProbe::default(), scroll, 11, 12),
        InlineVideoGuard::WaitingFirstPaint
    );
    // 激活后连过 3 帧仍未绘制（在屏外）：仅标记离屏，不卸载播放器。
    assert_eq!(
        evaluate_inline_video_guard(VideoViewportProbe::default(), scroll, 10, 13),
        InlineVideoGuard::Offscreen
    );
    // 完整落在 scroll 可视区内：允许显示且无需裁剪。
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
    assert_eq!(
        crate::platform::webview::inline_video_clip_rect(visible, scroll).map(|r| {
            (r.x, r.y, r.w, r.h)
        }),
        Some((360.0, 150.0, 660.0, 360.0))
    );
    // 上边越出 scroll.top：仍保留 Visible，由原生裁剪扣除工具栏区域。
    let clipped_top = VideoViewportProbe {
        origin: (360.0, 105.0),
        ..visible
    };
    assert_eq!(
        evaluate_inline_video_guard(clipped_top, scroll, 10, 13),
        InlineVideoGuard::Visible
    );
    let clipped = crate::platform::webview::inline_video_clip_rect(clipped_top, scroll)
        .expect("部分露出仍应有裁剪交集");
    assert_eq!((clipped.x, clipped.y), (360.0, 110.0));
    assert_eq!((clipped.w, clipped.h), (660.0, 355.0));
    // 下边越出 scroll.bottom：同样由裁剪收敛到视口内。
    let clipped_bottom = VideoViewportProbe {
        origin: (360.0, 400.0),
        size: (660.0, 320.0),
        ..visible
    };
    assert_eq!(
        evaluate_inline_video_guard(clipped_bottom, scroll, 10, 13),
        InlineVideoGuard::Visible
    );
    // 完全滚出视口：Offscreen（隐藏原生层但保留播放实例）。
    let scrolled_away = VideoViewportProbe {
        origin: (360.0, 800.0),
        size: (660.0, 360.0),
        ..visible
    };
    assert_eq!(
        evaluate_inline_video_guard(scrolled_away, scroll, 10, 13),
        InlineVideoGuard::Offscreen
    );
    assert!(crate::platform::webview::inline_video_clip_rect(scrolled_away, scroll).is_none());
    // 本帧未绘制（scroll.paint_gen > video.paint_gen，已滚出虚拟列表）：仅离屏隐藏。
    let scrolled_out = VideoViewportProbe {
        paint_gen: 11,
        ..visible
    };
    assert_eq!(
        evaluate_inline_video_guard(scrolled_out, scroll, 10, 13),
        InlineVideoGuard::Offscreen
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
    let portrait_h = video_block_height(720, 1280, 680.0, 800.0, None, 2.0);
    assert_eq!(portrait_h, 560.0);
    // 16:9 横屏按物理像素等比计算：2x 屏 680 宽 = 1360px → 765px = 382.5pt。
    let landscape_h = video_block_height(1920, 1080, 680.0, 800.0, None, 2.0);
    assert_eq!(landscape_h, 382.5);
    // 缺失宽高默认 16:9。
    assert_eq!(video_block_height(0, 0, 680.0, 800.0, None, 2.0), 382.5);

    // 多视频条目视频没有 poster 时返回 None，绝不串用文章 cover。
    let dir = std::env::temp_dir().join(format!("fullfold-vid-poster-{}", std::process::id()));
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

#[::core::prelude::v1::test]
fn video_poster_sniff_fallback_chain_and_multi_video_isolation() {
    use crate::ui::video::poster::{resolve_video_poster_for_item, resolve_video_specific_poster};
    const STATIC_WEBP: &[u8] = b"RIFF\x10\x00\x00\x00WEBPVP8 \x04\x00\x00\x00demo";
    const ANIMATED_WEBP: &[u8] =
        b"RIFF\x14\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x02\x00\x00\x00\x00\x00\x00";
    const STATIC_AVIF: &[u8] = b"\x00\x00\x00\x18ftypavif\x00\x00\x00\x00mif1miaf";
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let videos = dir.join("files/videos");
    std::fs::create_dir_all(&videos).unwrap();
    std::fs::write(videos.join("v1.webp"), STATIC_WEBP).unwrap();
    std::fs::write(videos.join("v2.webp"), ANIMATED_WEBP).unwrap();
    std::fs::write(videos.join("v3.avif"), STATIC_AVIF).unwrap();
    std::fs::write(videos.join("v4.jpg"), b"static-frame").unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([30, 60, 90, 255]))
        .save(videos.join("v5.png"))
        .unwrap();
    std::fs::write(dir.join("files/alt.webp"), STATIC_WEBP).unwrap();
    std::fs::write(dir.join("files/cover.webp"), STATIC_WEBP).unwrap();
    let thumb = dir.join("cache-entry-thumb.jpg");
    std::fs::write(&thumb, b"jpeg-thumb").unwrap();

    // 静态 WebP / AVIF 封面按字节嗅探放行，不因扩展名被误杀。
    let static_webp = ItemVideo {
        id: "v1".into(),
        poster: Some("files/videos/v1.webp".into()),
        ..Default::default()
    };
    assert_eq!(
        resolve_video_poster_path(Some(dir), Some(&static_webp), None),
        Some(videos.join("v1.webp"))
    );
    let static_avif = ItemVideo {
        id: "v3".into(),
        poster: Some("files/videos/v3.avif".into()),
        ..Default::default()
    };
    assert_eq!(
        resolve_video_poster_path(Some(dir), Some(&static_avif), None),
        Some(videos.join("v3.avif"))
    );

    // 兜底链：video.poster → <video poster> → files/videos/<vid>.{jpg,png,webp}。
    let attr_only = ItemVideo {
        id: "v1".into(),
        ..Default::default()
    };
    assert_eq!(
        resolve_video_specific_poster(Some(dir), Some(&attr_only), Some("files/alt.webp")),
        Some(dir.join("files/alt.webp"))
    );
    let by_file_jpg = ItemVideo {
        id: "v4".into(),
        ..Default::default()
    };
    assert_eq!(
        resolve_video_specific_poster(Some(dir), Some(&by_file_jpg), None),
        Some(videos.join("v4.jpg"))
    );
    let by_file_png = ItemVideo {
        id: "v5".into(),
        ..Default::default()
    };
    assert_eq!(
        resolve_video_specific_poster(Some(dir), Some(&by_file_png), None),
        Some(videos.join("v5.png"))
    );

    // 真动图封面不直连原件；单视频条目回退条目静态首帧缩略图。
    let animated = ItemVideo {
        id: "v2".into(),
        poster: Some("files/videos/v2.webp".into()),
        ..Default::default()
    };
    assert_eq!(
        resolve_video_poster_path(Some(dir), Some(&animated), None),
        None,
        "真动图封面不得作为 GPUI 静态图直连"
    );
    let mut single_item = base_article("cap_single", "单视频", None);
    single_item.videos = vec![animated.clone()];
    single_item.cover = Some("files/videos/v2.webp".into());
    assert_eq!(
        resolve_video_poster_for_item(
            Some(dir),
            Some(&single_item),
            Some(&animated),
            Some("files/videos/v2.webp"),
            Some(&thumb),
        ),
        Some(thumb.clone()),
        "动图封面必须走静态首帧缩略图"
    );

    // 单视频条目允许用静态 item.cover 兜底。
    let mut cover_item = base_article("cap_cover", "单视频封面", None);
    let v6 = ItemVideo {
        id: "v6".into(),
        ..Default::default()
    };
    cover_item.videos = vec![v6.clone()];
    cover_item.cover = Some("files/cover.webp".into());
    assert_eq!(
        resolve_video_poster_for_item(Some(dir), Some(&cover_item), Some(&v6), None, None),
        Some(dir.join("files/cover.webp"))
    );

    // 多视频条目绝不串用文章 cover / 列表缩略图。
    let mut multi_item = base_article("cap_multi", "多视频", None);
    multi_item.videos = vec![
        v6.clone(),
        ItemVideo {
            id: "v7".into(),
            ..Default::default()
        },
    ];
    multi_item.cover = Some("files/cover.webp".into());
    assert_eq!(
        resolve_video_poster_for_item(Some(dir), Some(&multi_item), Some(&v6), None, Some(&thumb)),
        None,
        "多视频条目绝不借用文章 cover / 列表缩略图"
    );
}

#[::core::prelude::v1::test]
fn b1_selection_popover_does_not_occlude_without_pending_selection() {
    use crate::ui::reader_pane::ReaderViewMode;
    // 无选区时即便刚发生 mouse_up，也绝不能判定为遮挡而秒杀原位视频。
    assert!(!crate::AppView::selection_popover_occludes(
        ReaderViewMode::Clean,
        false
    ));
    // 只有真实存在划词选区（pending_sel.is_some()）时才触发遮挡。
    assert!(crate::AppView::selection_popover_occludes(
        ReaderViewMode::Clean,
        true
    ));
    assert!(!crate::AppView::selection_popover_occludes(
        ReaderViewMode::Snapshot,
        true
    ));
}

#[::core::prelude::v1::test]
fn b2_followup_frame_triggers_on_scroll_resize_and_stale_video_probe() {
    let prev = ScrollViewportProbe {
        origin: (320.0, 110.0),
        size: (740.0, 600.0),
        scale: 2.0,
        paint_gen: 11,
    };
    let next_same = ScrollViewportProbe {
        paint_gen: 12,
        ..prev
    };
    let visible = VideoViewportProbe {
        origin: (360.0, 150.0),
        size: (660.0, 360.0),
        scale: 2.0,
        paint_gen: 12,
    };
    // 稳定在视口内、已同步且本帧已绘制、视口未变：不空转请求下一帧。
    assert!(!inline_video_needs_followup_frame(
        prev, next_same, visible, visible, false, 12
    ));
    // 刚滚出虚拟列表：video.paint_gen 落后于本帧且尚未隐藏 → 必须补帧触发离屏裁剪。
    let scrolled_out = VideoViewportProbe {
        paint_gen: 11,
        ..visible
    };
    assert!(inline_video_needs_followup_frame(
        prev,
        next_same,
        scrolled_out,
        visible,
        false,
        12
    ));
    // 已经落定为离屏且探针不变：停止补帧，避免停滚后空转。
    assert!(!inline_video_needs_followup_frame(
        prev,
        next_same,
        scrolled_out,
        scrolled_out,
        true,
        13
    ));
    // 滚动使视频块位置变化（探针与上次同步不同）：补一帧重新对齐原生裁剪。
    let moved = VideoViewportProbe {
        origin: (360.0, 170.0),
        ..visible
    };
    assert!(inline_video_needs_followup_frame(
        prev, next_same, moved, visible, false, 12
    ));
    // 缩窗导致 scroll 尺寸变化：必须补帧同步。
    let shrunk_scroll = ScrollViewportProbe {
        size: (740.0, 380.0),
        ..next_same
    };
    assert!(inline_video_needs_followup_frame(
        prev,
        shrunk_scroll,
        visible,
        visible,
        false,
        12
    ));
    // DPI/scale 变化也必须补帧同步。
    let scaled_scroll = ScrollViewportProbe {
        scale: 1.0,
        ..next_same
    };
    assert!(inline_video_needs_followup_frame(
        prev,
        scaled_scroll,
        visible,
        visible,
        false,
        12
    ));
}

#[::core::prelude::v1::test]
fn b3_multi_video_empty_fallback_key_only_matches_first_video() {
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};
    let mut state = crate::state::video::VideoState::default();
    let item_id = "cap_multi".to_string();
    let cancel_flag = Arc::new(AtomicBool::new(false));
    state.downloads.insert(
        (item_id.clone(), String::new()),
        crate::VideoDlUi {
            cancel: cancel_flag.clone(),
            downloaded: 512,
            total: Some(1024),
            speed_bps: Some(100),
            phase: "download",
            cancelling: false,
            auto_play: true,
        },
    );
    state
        .failures
        .insert((item_id.clone(), String::new()), "网络中断".to_string());

    // 空键 "" 仅允许匹配首条视频 v1，绝不能串污染 v2/v3 的进度条与失败提示。
    assert!(state.download_for(&item_id, "v1", true).is_some());
    assert!(state.download_for(&item_id, "v2", false).is_none());
    assert!(state.download_for(&item_id, "v3", false).is_none());
    assert_eq!(state.failure_for(&item_id, "v1", true), Some("网络中断"));
    assert_eq!(state.failure_for(&item_id, "v2", false), None);

    // 首条视频去重须同时认 "" 键，但不能挡住 v2 发起独立下载。
    assert!(state.is_downloading_slot(&item_id, Some("v1"), Some("v1")));
    assert!(!state.is_downloading_slot(&item_id, Some("v2"), Some("v1")));

    // 取消 v2 绝不能误杀正在下载的首条视频 ""。
    assert!(!state.cancel_slot(&item_id, "v2", false));
    assert!(!cancel_flag.load(Ordering::Relaxed));

    // 取消首条视频 v1 才命中 "" 并关闭 auto_play。
    assert!(state.cancel_slot(&item_id, "v1", true));
    assert!(cancel_flag.load(Ordering::Relaxed));
    assert!(
        !state
            .downloads
            .get(&(item_id, String::new()))
            .unwrap()
            .auto_play
    );
}

#[::core::prelude::v1::test]
fn b4_reader_indent_toggle_preserves_legacy_v0_prefix_and_toc_block_indices() {
    let mut legacy = base_article(
        "cap_legacy_toc",
        "旧单槽带目录",
        Some("https://x.com/u/status/8"),
    );
    legacy.platform = Some("x".to_string());
    legacy.video_file = Some("files/original.mp4".to_string());
    let md = "# 第一章\n\n这里是第一段包含高亮词的内容。\n\n## 第二节\n\n第二段文字。";

    let (disp_off, _map_off, toc_off) =
        crate::AppView::build_reader_display(Some(&legacy), md, false);
    let (disp_on, map_on, toc_on) = crate::AppView::build_reader_display(Some(&legacy), md, true);

    let head_marker = crate::ui::reader_pane::head_block::READER_HEAD_MARKER;
    let video_marker = "<video data-ff-id=\"v0\"></video>\n\n";
    assert!(disp_off.starts_with(&format!("{head_marker}{video_marker}")));
    assert!(
        disp_on.starts_with(&format!("{head_marker}{video_marker}")),
        "开启首行缩进后必须保留旧单槽前置 v0 视频块"
    );
    assert!(map_on.has_indent());
    assert_eq!(toc_off.len(), 2);
    assert_eq!(toc_on.len(), 2);
    // 块 0 为文章头部占位、块 1 为前置视频块，# 第一章 必须在块 2，目录 block_ix 不能错位。
    assert_eq!(toc_off[0].block_ix, 2);
    assert_eq!(toc_on[0].block_ix, 2);
    assert_eq!(toc_on[1].block_ix, toc_off[1].block_ix);

    let hl_start = md.find("高亮词").unwrap();
    let hl_end = hl_start + "高亮词".len();
    let r = map_on.to_display(hl_start..hl_end);
    assert_eq!(&disp_on[r.clone()], "高亮词");
    assert_eq!(map_on.to_source(r), hl_start..hl_end);
}

#[::core::prelude::v1::test]
fn b5_trash_and_empty_trash_cancel_inflight_downloads_and_guard_loading_clip() {
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};
    let mut state = crate::state::video::VideoState::default();
    let a = "cap_a".to_string();
    let b = "cap_b".to_string();
    let cancel_a = Arc::new(AtomicBool::new(false));
    let cancel_b = Arc::new(AtomicBool::new(false));
    for (id, flag) in [(&a, &cancel_a), (&b, &cancel_b)] {
        state.downloads.insert(
            (id.clone(), "v1".to_string()),
            crate::VideoDlUi {
                cancel: flag.clone(),
                downloaded: 100,
                total: Some(1000),
                speed_bps: None,
                phase: "download",
                cancelling: false,
                auto_play: true,
            },
        );
    }
    state.activate_video(a.clone(), "v1".to_string());

    // 移入回收站 / 彻底删除 cap_a：必须取消其下载、关闭 auto_play 并卸载活跃视频，不影响 cap_b。
    state.clear_pending_if_in(&[a.clone()]);
    assert!(cancel_a.load(Ordering::Relaxed));
    assert!(
        !state
            .downloads
            .get(&(a.clone(), "v1".into()))
            .unwrap()
            .auto_play
    );
    assert!(state.active_video.is_none());
    assert!(!cancel_b.load(Ordering::Relaxed));
    assert!(
        state
            .downloads
            .get(&(b.clone(), "v1".into()))
            .unwrap()
            .auto_play
    );

    // 清空回收站命中的在飞下载也必须取消并禁用 auto_play。
    state.cancel_downloads_where(|id| id == &b);
    assert!(cancel_b.load(Ordering::Relaxed));
    assert!(
        !state
            .downloads
            .get(&(b.clone(), "v1".into()))
            .unwrap()
            .auto_play
    );

    // 切条目过渡期（clip.loading == true 或 clip.item.id != id）禁止脏写。
    assert!(!crate::AppView::clip_matches_loaded_parts(
        &a,
        true,
        Some(&b),
        &a
    ));
    assert!(!crate::AppView::clip_matches_loaded_parts(
        &a,
        false,
        Some(&b),
        &a
    ));
    assert!(!crate::AppView::clip_matches_loaded_parts(
        &a,
        true,
        Some(&a),
        &a
    ));
    assert!(crate::AppView::clip_matches_loaded_parts(
        &a,
        false,
        Some(&a),
        &a
    ));
}

#[::core::prelude::v1::test]
fn b6_player_html_escapes_script_breakout_and_rejects_unsafe_ids_and_nan_ipc() {
    let evil_id = "</script><img src=x onerror=alert(1)>&\u{2028}\u{2029}";
    let html = player_html(&VideoPage {
        video_id: evil_id.to_string(),
        title: "测试".to_string(),
        poster: None,
        file: "original.mp4".to_string(),
        autoplay: true,
        resume_ms: None,
        is_gif: false,
        native_controls: true,
    });
    // `<script>` 内严禁出现未转义的 `</script>`（整页只能有末尾那 1 处闭合标签）。
    assert_eq!(html.matches("</script>").count(), 1);
    assert!(html.contains("\\u003c/script\\u003e\\u003cimg"));
    assert!(html.contains("\\u0026"));
    assert!(!html.contains('\u{2028}'));
    assert!(!html.contains('\u{2029}'));

    // parse_video_block_html 严格限制 data-ff-id 仅允许 [A-Za-z0-9_-] 且长度 1..=32。
    for bad in [
        "<video data-ff-id=\"</script>\"></video>",
        "<video data-ff-id=\"../evil\"></video>",
        "<video data-ff-id=\"v 1\"></video>",
        "<video data-ff-id=\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"></video>",
    ] {
        assert!(
            parse_video_block_html(bad).is_none(),
            "应拒绝非法 ID: {bad}"
        );
    }
    assert_eq!(
        parse_video_block_html("<video data-ff-id=\"v_1-ok\"></video>")
            .map(|d| d.video_id)
            .as_deref(),
        Some("v_1-ok")
    );

    // NaN / Infinity / 负数 / 非法 video_id 进度 IPC 全部拒绝。
    for bad_msg in [
        r#"{"type":"video-progress","video_id":"v1","sec":NaN}"#,
        r#"{"type":"video-progress","video_id":"v1","sec":Infinity}"#,
        r#"{"type":"video-progress","video_id":"v1","sec":"NaN"}"#,
        r#"{"type":"video-progress","video_id":"v1","sec":1e309}"#,
        r#"{"type":"video-progress","video_id":"v1","sec":-2.5}"#,
        r#"{"type":"video-progress","video_id":"</script>","sec":10.0}"#,
    ] {
        assert_eq!(
            parse_video_progress_message(bad_msg),
            None,
            "应拒绝: {bad_msg}"
        );
    }
    assert_eq!(
        parse_video_progress_message(r#"{"type":"video-progress","video_id":"v1","sec":12.5}"#),
        Some(("v1".to_string(), 12.5))
    );
    let mut vs = crate::state::video::VideoState::default();
    vs.activate_video("cap_1".into(), "v1".into());
    vs.record_progress("v1", f64::NAN);
    vs.record_progress("v1", f64::INFINITY);
    vs.record_progress("v1", f64::NEG_INFINITY);
    vs.record_progress("v1", -1.0);
    assert!(vs.resume_sec.is_empty());
}

#[::core::prelude::v1::test]
fn b7_broken_system_yt_dlp_shim_falls_back_to_managed_and_scans_all_candidates() {
    use crate::video_extras::{ProbeVerdict, select_tool_path_from_candidates};
    use fullfold_core::video::EngineTool;

    let dir = std::env::temp_dir().join(format!("fullfold-b7-shim-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let managed = dir.join("managed-yt-dlp");
    std::fs::write(&managed, vec![0u8; 3 * 1024 * 1024]).unwrap();

    let broken_shebang = dir.join("broken-shebang-yt-dlp");
    std::fs::write(
        &broken_shebang,
        b"#!/nonexistent/fullfold/missing_python\nexit 0\n",
    )
    .unwrap();

    let broken_exit = dir.join("broken-exit-yt-dlp");
    let healthy_sys = dir.join("healthy-sys-yt-dlp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&broken_exit, b"#!/bin/sh\nexit 1\n").unwrap();
        std::fs::write(&healthy_sys, b"#!/bin/sh\necho 2026.01.01\n").unwrap();
        for p in [&managed, &broken_shebang, &broken_exit, &healthy_sys] {
            let mut perms = std::fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(p, perms).unwrap();
        }
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&broken_exit, vec![0x4du8; 64 * 1024]).unwrap();
        std::fs::write(&healthy_sys, vec![0x4du8; 64 * 1024]).unwrap();
    }

    let search_dirs = vec![dir.clone()];

    // 1) 损坏 shebang 候选必须被直接过滤并回退托管版。
    assert_eq!(
        select_tool_path_from_candidates(
            EngineTool::YtDlp,
            Some(managed.clone()),
            vec![broken_shebang.clone()],
            &search_dirs,
            |_| ProbeVerdict::Usable,
        ),
        Some(managed.clone())
    );

    // 2) --version 探针失败的坏 shim 必须回退托管版，绝不劫持完好托管引擎。
    assert_eq!(
        select_tool_path_from_candidates(
            EngineTool::YtDlp,
            Some(managed.clone()),
            vec![broken_exit.clone()],
            &search_dirs,
            |_| ProbeVerdict::Broken,
        ),
        Some(managed.clone())
    );

    // 3) 探针尚在 Pending（未确认可用）且存在托管版时安全回退托管版。
    assert_eq!(
        select_tool_path_from_candidates(
            EngineTool::YtDlp,
            Some(managed.clone()),
            vec![healthy_sys.clone()],
            &search_dirs,
            |_| ProbeVerdict::Pending,
        ),
        Some(managed.clone())
    );

    // 4) 遍历全部 PATH 候选：跳过前两个损坏候选，选中第三个完好原生系统版。
    assert_eq!(
        select_tool_path_from_candidates(
            EngineTool::YtDlp,
            Some(managed.clone()),
            vec![broken_shebang, broken_exit.clone(), healthy_sys.clone()],
            &search_dirs,
            |p| {
                if p == broken_exit {
                    ProbeVerdict::Broken
                } else {
                    ProbeVerdict::Usable
                }
            },
        ),
        Some(healthy_sys)
    );

    // 5) 候选与托管版同文件时必须排除，不误判为独立系统版。
    assert_eq!(
        select_tool_path_from_candidates(
            EngineTool::YtDlp,
            Some(managed.clone()),
            vec![managed.clone()],
            &search_dirs,
            |_| ProbeVerdict::Usable,
        ),
        Some(managed)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[::core::prelude::v1::test]
fn b8_coverless_pure_video_derives_dir_and_falls_back_to_clip_video_file() {
    let dir = std::env::temp_dir().join(format!("fullfold-b8-vid-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files = dir.join("files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(dir.join("item.json"), b"{}").unwrap();
    let mp4 = files.join("original.mp4");
    std::fs::write(&mp4, b"fake-mp4").unwrap();

    // 从 summary.path 反推条目目录与挂载根 files/。
    assert_eq!(item_dir_from_file(&mp4), Some(dir.clone()));
    assert_eq!(files_root_for_video_file(None, &mp4), Some(files.clone()));

    // 无封面纯视频 / 历史缺 video_file 条目：clip.dir == None 且 video.file == None 时，
    // v0 兼容回退到 clip.video.file 正常播放。
    let mut legacy = base_article(
        "cap_pure",
        "无封面纯视频",
        Some("https://x.com/u/status/99"),
    );
    legacy.kind = ItemKind::Video;
    let v0 = legacy.effective_videos().into_iter().next().unwrap();
    assert!(v0.file.is_none());
    let clip_video = crate::bg::ReaderVideoState {
        ready: true,
        file: Some(mp4.clone()),
    };
    assert_eq!(
        resolve_playable_video_file(None, &legacy, &v0, Some(&clip_video)),
        Some(mp4.clone())
    );

    // 多视频条目的非首槽未下载视频 v2 绝不能误回退到 clip.video.file。
    let mut multi = base_article("cap_m", "多视频", Some("https://x.com/u/status/100"));
    multi.videos = vec![
        ItemVideo {
            id: "v1".into(),
            file: Some("files/original.mp4".into()),
            ..Default::default()
        },
        ItemVideo {
            id: "v2".into(),
            file: None,
            ..Default::default()
        },
    ];
    assert_eq!(
        resolve_playable_video_file(Some(&dir), &multi, &multi.videos[1], Some(&clip_video)),
        None
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[::core::prelude::v1::test]
fn item55_inline_play_error_and_offscreen_state_lifecycle() {
    let mut state = crate::state::video::VideoState::default();
    state.paint_gen = 5;
    state.activate_video("cap_1".into(), "v1".into());
    assert!(!state.active_video_offscreen);
    assert_eq!(state.inline_play_error_for("cap_1", "v1"), None);

    // 写入内嵌播放错误：自动卸载活跃槽位，保留对应槽位错误文案，不串污染其它槽位。
    state.set_inline_play_error("cap_1".into(), "v1".into(), "无法初始化播放器".into());
    assert!(state.active_video.is_none());
    assert!(!state.active_video_offscreen);
    assert_eq!(
        state.inline_play_error_for("cap_1", "v1"),
        Some("无法初始化播放器")
    );
    assert_eq!(state.inline_play_error_for("cap_1", "v2"), None);

    // 再次激活或显式清除时必须清空旧错误并复位离屏/同步探针。
    state.activate_video("cap_1".into(), "v1".into());
    state.active_video_offscreen = true;
    state.activate_video("cap_1".into(), "v1".into());
    assert!(!state.active_video_offscreen);
    assert_eq!(state.inline_play_error_for("cap_1", "v1"), None);

    state.set_inline_play_error("cap_1".into(), "v1".into(), "路径无效".into());
    state.clear_inline_play_error();
    assert_eq!(state.inline_play_error_for("cap_1", "v1"), None);
}

#[cfg(unix)]
#[::core::prelude::v1::test]
fn item55_video_page_for_handles_symlinked_files_root() {
    use std::os::unix::fs::symlink;

    let base = std::env::temp_dir().join(format!("fullfold-item55-sym-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let real_files = base.join("real/files");
    let videos = real_files.join("videos");
    std::fs::create_dir_all(&videos).unwrap();
    let mp4 = videos.join("v1.mp4");
    std::fs::write(&mp4, b"fake-mp4").unwrap();
    let link_dir = base.join("link_files");
    symlink(&real_files, &link_dir).unwrap();

    // 符号链接路径与规范路径混用（如 macOS /var vs /private/var）仍必须解析出合法 VideoPage。
    let linked_mp4 = link_dir.join("videos/v1.mp4");
    let page = crate::platform::webview::video_page_for(
        "v1",
        "测试视频",
        None,
        &linked_mp4,
        &real_files,
        true,
        None,
        false,
    )
    .expect("应通过 canonicalize 回退解析相对路径");
    assert_eq!(page.file, "videos/v1.mp4");
    assert_eq!(page.video_id, "v1");

    let _ = std::fs::remove_dir_all(&base);
}

#[::core::prelude::v1::test]
fn download_link_expired_hint_keeps_retry_and_only_offers_valid_source_page() {
    use crate::i18n::{Lang, t, translate_for};
    use crate::video_intake::{
        VIDEO_LINK_EXPIRED_HINT, VIDEO_LOGIN_REQUIRED_HINT, download_error_text,
        download_failure_source_url,
    };
    use fullfold_core::video::VideoError as E;

    // 404/410 专属提示：明确不武断，保留重试指引，不泄露 HTTP 状态码。
    let expired = download_error_text(&E::LinkExpired("HTTP 410".into()));
    assert_eq!(expired, t(VIDEO_LINK_EXPIRED_HINT));
    assert!(
        expired.contains("可能") && expired.contains("失效"),
        "{expired}"
    );
    assert!(expired.contains("重试"), "{expired}");
    assert!(
        !expired.contains("410") && !expired.contains("404"),
        "提示不得泄露原始状态码：{expired}"
    );
    assert_ne!(expired, t(VIDEO_LOGIN_REQUIRED_HINT));

    // 其他失败原因语义保持不变；通用 Unsupported 不得被误判为链接过期。
    let unsupported = download_error_text(&E::Unsupported("HTTP 500".into()));
    assert!(unsupported.contains("暂不支持"), "{unsupported}");
    assert_ne!(unsupported, expired);
    assert_ne!(unsupported, t(VIDEO_LINK_EXPIRED_HINT));
    let login = download_error_text(&E::LoginRequired("HTTP 401".into()));
    assert_eq!(login, t(VIDEO_LOGIN_REQUIRED_HINT));
    assert_ne!(login, expired);
    let network = download_error_text(&E::Network("HTTP 503".into()));
    assert!(network.contains("网络"), "{network}");
    assert_ne!(network, expired);

    // 英文翻译存在且仍是非武断的过期提示。
    let en = translate_for(Lang::En, VIDEO_LINK_EXPIRED_HINT);
    assert_ne!(en, VIDEO_LINK_EXPIRED_HINT, "必须提供英文译文");
    let en_lower = en.to_ascii_lowercase();
    assert!(
        en_lower.contains("may") && en_lower.contains("expired"),
        "{en}"
    );
    assert!(en_lower.contains("retry"), "{en}");
    assert!(!en.contains("404") && !en.contains("410"), "{en}");

    // 登录提示优先使用条目真实视频页（与失效提示复用同一校验），非链接失效类错误不显示入口。
    let page = "https://example.com/post/1";
    let source = Some("https://example.com/original");
    assert_eq!(
        download_failure_source_url(&login, page, None, source).as_deref(),
        Some(page)
    );
    assert_eq!(
        download_failure_source_url(&login, "", None, source).as_deref(),
        source
    );
    for reason in [&unsupported, &network, "下载失败：未识别的错误"] {
        assert_eq!(
            download_failure_source_url(reason, page, None, source),
            None
        );
    }

    let failure_source_page_url =
        |page, media, source| download_failure_source_url(&expired, page, media, source);

    // 原网页校验：有效页面可用；视频文件直链（按扩展名或等于已知媒体直链）
    // 绝不能冒充原网页，条目来源页有效时才回退。
    assert_eq!(
        failure_source_page_url(
            "https://example.com/post/1",
            Some("https://cdn.example.com/a.mp4"),
            Some("https://example.com/fallback"),
        )
        .as_deref(),
        Some("https://example.com/post/1")
    );
    assert_eq!(
        failure_source_page_url(
            "https://cdn.example.com/a.mp4",
            Some("https://cdn.example.com/a.mp4"),
            Some("https://example.com/post/1"),
        )
        .as_deref(),
        Some("https://example.com/post/1"),
        "视频直链不得冒充原网页，应回退到合法来源页"
    );
    assert_eq!(
        failure_source_page_url(
            "https://cdn.example.com/a.mp4",
            None,
            Some("https://example.com/post/1"),
        )
        .as_deref(),
        Some("https://example.com/post/1")
    );
    assert_eq!(
        failure_source_page_url(
            "https://cdn.example.com/a.mp4",
            Some("https://cdn.example.com/a.mp4"),
            None,
        ),
        None,
        "只有视频直链时不得把它当成原网页"
    );
    assert_eq!(
        failure_source_page_url(
            "https://cdn.example.com/a.mp4",
            None,
            Some("https://cdn.example.com/a.mp4"),
        ),
        None,
        "条目来源页本身是视频直链时同样不显示"
    );
    assert_eq!(
        failure_source_page_url(
            "https://cdn.example.com/signed?id=1",
            Some("https://cdn.example.com/signed?id=1"),
            None,
        ),
        None,
        "无扩展名签名直链与 media_url 相同也不能当原网页"
    );
    // 无原页或不合法协议不显示入口。
    assert_eq!(failure_source_page_url("", None, None), None);
    assert_eq!(
        failure_source_page_url("javascript:alert(1)", None, None),
        None
    );
    assert_eq!(
        failure_source_page_url("", None, Some("file:///tmp/a")),
        None
    );
    assert_eq!(
        failure_source_page_url("", None, Some("https://example.com/post")),
        Some("https://example.com/post".to_string())
    );

    // 失败态绑定视频槽位、不自动发起下载；成功消息路径移除匹配失败后清空且不串视频。
    let mut state = crate::state::video::VideoState::default();
    state
        .failures
        .insert(("cap_expired".into(), "v1".into()), expired.clone());
    assert_eq!(
        state.failure_for("cap_expired", "v1", true),
        Some(expired.as_str())
    );
    assert_eq!(state.failure_for("cap_expired", "v2", false), None);
    assert!(state.downloads.is_empty(), "下载失败不得自动再发起下载");
    state.failures.remove(&("cap_expired".into(), "v1".into()));
    assert_eq!(state.failure_for("cap_expired", "v1", true), None);
}


#[::core::prelude::v1::test]
fn legacy_multi_video_prefix_hides_successors_and_groups_as_one_run() {
    use crate::ui::reader_video_group::{VideoRunClaim, build_video_run_index};
    let mut multi = base_article("cap_multi_old", "旧多视频文章", Some("https://x.com/u/status/11"));
    multi.videos = vec![
        ItemVideo { id: "v0".to_string(), page_url: "https://x.com/u/status/11".to_string(), ..Default::default() },
        ItemVideo { id: "v1".to_string(), page_url: "https://x.com/u/status/11".to_string(), ..Default::default() },
        ItemVideo { id: "v2".to_string(), page_url: "https://x.com/u/status/11".to_string(), ..Default::default() },
    ];
    let prefix = legacy_video_prefix(&multi, "正文");
    assert!(prefix.starts_with("<video data-ff-id=\"v0\"></video>"));
    assert_eq!(prefix.matches("<!--fullfold-hidden-video:").count(), 2);
    let display = format!("{prefix}正文");
    let claims = build_video_run_index(&display);
    assert_eq!(claims.len(), 1, "旧多视频前缀应只登记一组");
    let run = claims.values().find_map(|claim| match claim {
        VideoRunClaim::Run(run) => Some(run),
    });
    let run = run.expect("旧多视频前缀应识别为视频组");
    assert_eq!(run.len(), 3);
    assert_eq!(run[0].video_id, "v0");
    assert_eq!(run[1].video_id, "v1");
    assert_eq!(run[2].video_id, "v2");
}


#[::core::prelude::v1::test]
fn logical_rect_clip_helpers_subtract_overlays_and_keep_partial_video_visible() {
    use crate::platform::webview::{
        LogicalRect, inline_video_clip_rect, intersect_logical_rects, subtract_logical_rects,
    };

    let clip = inline_video_clip_rect(
        VideoViewportProbe {
            origin: (100.0, 40.0),
            size: (640.0, 360.0),
            scale: 2.0,
            paint_gen: 1,
        },
        ScrollViewportProbe {
            origin: (0.0, 100.0),
            size: (800.0, 500.0),
            scale: 2.0,
            paint_gen: 1,
        },
    )
    .expect("部分露出的视频必须与滚动视口有交集");
    assert_eq!(clip, LogicalRect::new(100.0, 100.0, 640.0, 300.0));

    let gone = inline_video_clip_rect(
        VideoViewportProbe {
            origin: (100.0, 0.0),
            size: (640.0, 360.0),
            scale: 2.0,
            paint_gen: 1,
        },
        ScrollViewportProbe {
            origin: (0.0, 500.0),
            size: (800.0, 500.0),
            scale: 2.0,
            paint_gen: 1,
        },
    );
    assert_eq!(gone, None, "完全滚出滚动视口时没有可裁出的交集");

    let keep = LogicalRect::new(0.0, 0.0, 800.0, 600.0);
    let pieces = subtract_logical_rects(keep, &[LogicalRect::new(500.0, 100.0, 200.0, 400.0)]);
    assert_eq!(pieces.len(), 4, "内嵌遮挡矩形需切成互不重叠的上下左右四块可见区域");
    assert_eq!(pieces[0], LogicalRect::new(0.0, 0.0, 800.0, 100.0));
    assert_eq!(pieces[1], LogicalRect::new(0.0, 500.0, 800.0, 100.0));
    assert_eq!(pieces[2], LogicalRect::new(0.0, 100.0, 500.0, 400.0));
    assert_eq!(pieces[3], LogicalRect::new(700.0, 100.0, 100.0, 400.0));
    let area: f32 = pieces.iter().map(|r| r.w * r.h).sum();
    assert!((area - (800.0 * 600.0 - 200.0 * 400.0)).abs() < 0.01);
    assert_eq!(
        subtract_logical_rects(LogicalRect::new(0.0, 0.0, 100.0, 100.0), &[keep]),
        Vec::new(),
        "被完全遮挡时返回空列表"
    );
    assert_eq!(
        intersect_logical_rects(
            LogicalRect::new(0.0, 0.0, 10.0, 10.0),
            LogicalRect::new(10.0, 0.0, 10.0, 10.0)
        ),
        None,
        "相邻无边矩形不算正面积交集"
    );
}

#[::core::prelude::v1::test]
fn multi_rect_clip_union_and_macos_hit_region_keep_two_to_four_blocks() {
    use crate::platform::webview::{
        LogicalRect, hit_region_contains, local_hit_rects, merge_clip_rects,
        subtract_logical_rects,
    };

    let area = |rects: &[(i32, i32, u32, u32)]| -> u64 {
        rects.iter().map(|&(_, _, w, h)| u64::from(w) * u64::from(h)).sum()
    };
    let covers = |rects: &[(i32, i32, u32, u32)], x: i32, y: i32| -> bool {
        rects.iter().any(|&(rx, ry, w, h)| {
            x >= rx && x < rx.saturating_add(w as i32) && y >= ry && y < ry.saturating_add(h as i32)
        })
    };

    // 2 块分离裁剪：并集两块都保留。
    let two = [(0, 0, 100, 100), (200, 0, 100, 100)];
    let merged = merge_clip_rects(&two);
    assert_eq!(area(&merged), 20_000);
    assert!(covers(&merged, 50, 50) && covers(&merged, 250, 50));
    assert!(!covers(&merged, 150, 50));

    // 3 块部分重叠：不得丢块，也不得重复覆盖（面积精确等于并集）。
    let three = [(0, 0, 20, 10), (10, 0, 20, 10), (0, 10, 30, 5)];
    let merged = merge_clip_rects(&three);
    assert_eq!(area(&merged), 450, "重叠区域只能计一次且三块并集完整");
    assert!(covers(&merged, 5, 5) && covers(&merged, 25, 5) && covers(&merged, 15, 12));

    // 4 块（标注面板扣除后的上下左右四块）：与 subtract_logical_rects 可视化裁剪一致。
    let keep = LogicalRect::new(0.0, 0.0, 800.0, 600.0);
    let pieces = subtract_logical_rects(keep, &[LogicalRect::new(500.0, 100.0, 200.0, 400.0)]);
    let physical: Vec<(i32, i32, u32, u32)> = pieces
        .iter()
        .map(|r| (r.x as i32, r.y as i32, r.w as u32, r.h as u32))
        .collect();
    assert_eq!(physical.len(), 4);
    let merged = merge_clip_rects(&physical);
    assert_eq!(area(&merged), 800 * 600 - 200 * 400);
    assert!(covers(&merged, 20, 50) && covers(&merged, 20, 550));
    assert!(covers(&merged, 20, 300) && covers(&merged, 750, 300));
    assert!(!covers(&merged, 550, 300), "被标注面板遮住的中心孔洞必须仍被裁掉");
    assert!(merge_clip_rects(&[]).is_empty());

    // macOS 命中区与视觉裁剪同源：物理像素按 scale 换算，裁掉区域不命中。
    let hit = local_hit_rects(&[(100, 100, 200, 200), (400, 50, 100, 100)], 2.0);
    assert_eq!(hit[0], LogicalRect::new(50.0, 50.0, 100.0, 100.0));
    assert_eq!(hit[1], LogicalRect::new(200.0, 25.0, 50.0, 50.0));
    assert!(hit_region_contains(&hit, (60.0, 60.0)));
    assert!(hit_region_contains(&hit, (220.0, 40.0)));
    assert!(!hit_region_contains(&hit, (180.0, 60.0)), "被裁区域必须穿透给 GPUI");
    assert!(!hit_region_contains(&[], (10.0, 10.0)), "Some(&[]) 应完全不可命中");
}

#[::core::prelude::v1::test]
fn macos_native_frame_and_mask_conversion_keep_top_bar_and_bottom_edge_flush() {
    use crate::platform::webview::{
        inline_video_clip_rect, layer_mask_piece_frame, local_clip_rects, parent_frame_origin_y,
        physical_rect, LogicalRect, ScrollViewportProbe, VideoViewportProbe,
    };

    // 父视图坐标换算：GPUIView（未翻转）与翻转宿主都要把 top-left 逻辑点放到正确位置。
    assert_eq!(parent_frame_origin_y(100.0, 50.0, 800.0, true), 100.0);
    assert_eq!(parent_frame_origin_y(100.0, 50.0, 800.0, false), 650.0);

    // 纯几何两分支：true 保持顶部原点（y 原样），false 按 bottom-up 翻转。
    // 注意 macOS 真窗实测：mask 子层始终按 bottom-up 解释（宿主视图 isFlipped 与
    // layer.isGeometryFlipped 即使为 true 也一样），所以 macos.rs 固定传 false。
    assert_eq!(
        layer_mask_piece_frame((0, 0, 1360, 765), 2.0, 382.5, true),
        (0.0, 0.0, 680.0, 382.5)
    );
    let top_cut_flipped = layer_mask_piece_frame((0, 80, 1360, 685), 2.0, 382.5, true);
    assert_eq!(top_cut_flipped, (0.0, 40.0, 680.0, 342.5));
    assert_eq!(top_cut_flipped.1 + top_cut_flipped.3, 382.5, "顶部滚动裁剪后底边仍与 frame 底边齐平");
    assert_eq!(
        layer_mask_piece_frame((0, 80, 1360, 685), 2.0, 382.5, false),
        (0.0, 0.0, 680.0, 342.5),
        "bottom-up 翻转后顶部裁剪带落到底部"
    );
    assert_eq!(
        layer_mask_piece_frame((0, 0, 1360, 400), 2.0, 382.5, true),
        (0.0, 0.0, 680.0, 200.0)
    );
    assert_eq!(
        layer_mask_piece_frame((0, 0, 1360, 400), 2.0, 382.5, false),
        (0.0, 182.5, 680.0, 200.0)
    );
    // 真窗菜单挖洞：物理 (403,0,496,380) 在 scale=2、宿主高 382.5 时按 bottom-up
    // 落到 y=192.5（而非 y=0），即窗口顶部菜单区域，不再镜像到底部。
    assert_eq!(
        layer_mask_piece_frame((403, 0, 496, 380), 2.0, 382.5, false),
        (201.5, 192.5, 248.0, 190.0)
    );

    // 正文上滚越过顶栏：裁剪交集顶边 = 滚动视口顶栏下沿 52，绝不把 mask 伸进顶部栏。
    let scroll = ScrollViewportProbe {
        origin: (320.0, 52.0),
        size: (740.0, 600.0),
        scale: 2.0,
        paint_gen: 12,
    };
    let scrolled = VideoViewportProbe {
        origin: (360.0, -68.0),
        size: (660.0, 382.5),
        scale: 2.0,
        paint_gen: 12,
    };
    let clip = inline_video_clip_rect(scrolled, scroll).expect("部分露出应保留交集");
    assert_eq!(clip, LogicalRect::new(360.0, 52.0, 660.0, 262.5));
    let physical = physical_rect(
        (
            scrolled.origin.0 as f64,
            scrolled.origin.1 as f64,
            scrolled.size.0 as f64,
            scrolled.size.1 as f64,
        ),
        2.0,
    );
    assert_eq!(physical, (720, -136, 1320, 765));
    let local = local_clip_rects(
        physical,
        &[(clip.x as f64, clip.y as f64, clip.w as f64, clip.h as f64)],
        2.0,
    )
    .expect("部分可见必须下发裁剪");
    assert_eq!(local, vec![(0, 240, 1320, 525)]);
    let host_h = physical.3 as f64 / 2.0;
    // 两分支纯几何：true 贴近顶部（旧假设），false 贴近底部（macOS 实际路径）。
    let flipped = layer_mask_piece_frame(local[0], 2.0, host_h, true);
    assert_eq!(flipped, (0.0, 120.0, 660.0, 262.5));
    assert_eq!(
        flipped.1 + flipped.3,
        host_h,
        "true 分支底边与 frame 底边重合"
    );
    let unflipped = layer_mask_piece_frame(local[0], 2.0, host_h, false);
    assert_eq!(unflipped, (0.0, 0.0, 660.0, 262.5));

    // 完整落在滚动视口内：裁剪等于整个 frame 时不下发 mask（无半像素/边缘误差）。
    let visible = VideoViewportProbe {
        origin: (360.0, 150.0),
        size: (660.0, 382.5),
        scale: 2.0,
        paint_gen: 12,
    };
    let full_clip = inline_video_clip_rect(visible, scroll).unwrap();
    let full_physical = physical_rect(
        (
            visible.origin.0 as f64,
            visible.origin.1 as f64,
            visible.size.0 as f64,
            visible.size.1 as f64,
        ),
        2.0,
    );
    assert_eq!(
        local_clip_rects(
            full_physical,
            &[(
                full_clip.x as f64,
                full_clip.y as f64,
                full_clip.w as f64,
                full_clip.h as f64,
            )],
            2.0,
        ),
        None
    );
}

#[::core::prelude::v1::test]
fn inline_stage_stays_opaque_and_dark_under_native_player() {
    let stage = crate::palette::inline_video_stage();
    assert_eq!(stage.a, 1.);
    assert!(stage.l < 0.15);
    let source = include_str!("../../src/ui/reader_video.rs");
    let stage_body = source.split("let mut stage = div()").nth(1).unwrap().split(".on_mouse_down").next().unwrap();
    assert!(stage_body.contains(".bg(crate::palette::inline_video_stage())"));
    assert!(!stage_body.contains("p.canvas"));
}

#[::core::prelude::v1::test]
fn x_post_meta_only_hides_generated_prefix_and_preserves_offsets() {
    let mut item = base_article("cap_x_old", "第一句。", Some("https://x.com/alice/status/123"));
    item.author = Some("Alice (@alice)".into());
    item.published_at = Some("2026-12-26T09:04:00Z".into());
    let meta = "*作者：Alice (@alice) · 发布：2026-12-26*";
    let raw = format!("{meta}\n\n第一句。\n\n{meta}");
    assert!(should_hide_duplicate_title(&item, &raw));
    let (display, map, _) = crate::AppView::build_reader_display(Some(&item), &raw, false);
    assert_eq!(display.matches(meta).count(), 1);
    let at = display.find("第一句。").unwrap();
    assert_eq!(&raw[map.to_source(at..at+"第一句。".len())], "第一句。");
    assert!(!should_hide_duplicate_title(&item, "<!--fullfold-x-article-->\n\n第一句。"));
    let other = raw.replace("Alice", "Bob");
    assert!(crate::AppView::build_reader_display(Some(&item), &other, false).0.contains("Bob"));
    assert!(is_generic_image_alt("Article cover image"));
}
