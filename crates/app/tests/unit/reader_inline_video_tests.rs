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
        scale: 2.0,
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

#[::core::prelude::v1::test]
fn b1_selection_popover_does_not_occlude_without_pending_selection() {
    use crate::ui::reader_pane::ReaderViewMode;
    // 无选区时即便刚发生 mouse_up 写入 sel_popover_pos，也绝不能判定为遮挡而秒杀原位视频。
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
    // 稳定在视口内且本帧已绘制、视口未变：不空转请求下一帧。
    assert!(!inline_video_needs_followup_frame(
        prev, next_same, visible, 12
    ));
    // 刚滚出虚拟列表：video.paint_gen 落后于本帧 → 必须补帧让下一帧卸载 WebView。
    let scrolled_out = VideoViewportProbe {
        paint_gen: 11,
        ..visible
    };
    assert!(inline_video_needs_followup_frame(
        prev,
        next_same,
        scrolled_out,
        12
    ));
    // 缩窗导致 scroll 底边收窄：必须补帧立即触发越界裁决，消除停帧穿透底栏。
    let shrunk_scroll = ScrollViewportProbe {
        size: (740.0, 380.0),
        ..next_same
    };
    assert!(inline_video_needs_followup_frame(
        prev,
        shrunk_scroll,
        visible,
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
    assert!(!state.downloads.get(&(item_id, String::new())).unwrap().auto_play);
}

#[::core::prelude::v1::test]
fn b4_reader_indent_toggle_preserves_legacy_v0_prefix_and_toc_block_indices() {
    let mut legacy = base_article("cap_legacy_toc", "旧单槽带目录", Some("https://x.com/u/status/8"));
    legacy.platform = Some("x".to_string());
    legacy.video_file = Some("files/original.mp4".to_string());
    let md = "# 第一章\n\n这里是第一段包含高亮词的内容。\n\n## 第二节\n\n第二段文字。";

    let (disp_off, _map_off, toc_off) = crate::AppView::build_reader_display(Some(&legacy), md, false);
    let (disp_on, map_on, toc_on) = crate::AppView::build_reader_display(Some(&legacy), md, true);

    assert!(disp_off.starts_with("<video data-ff-id=\"v0\"></video>\n\n"));
    assert!(
        disp_on.starts_with("<video data-ff-id=\"v0\"></video>\n\n"),
        "开启首行缩进后必须保留旧单槽前置 v0 视频块"
    );
    assert!(map_on.has_indent());
    assert_eq!(toc_off.len(), 2);
    assert_eq!(toc_on.len(), 2);
    // 块 0 为前置视频块，# 第一章 必须在块 1，目录 block_ix 不能错位。
    assert_eq!(toc_off[0].block_ix, 1);
    assert_eq!(toc_on[0].block_ix, 1);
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
    assert!(!state.downloads.get(&(a.clone(), "v1".into())).unwrap().auto_play);
    assert!(state.active_video.is_none());
    assert!(!cancel_b.load(Ordering::Relaxed));
    assert!(state.downloads.get(&(b.clone(), "v1".into())).unwrap().auto_play);

    // 清空回收站命中的在飞下载也必须取消并禁用 auto_play。
    state.cancel_downloads_where(|id| id == &b);
    assert!(cancel_b.load(Ordering::Relaxed));
    assert!(!state.downloads.get(&(b.clone(), "v1".into())).unwrap().auto_play);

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
        remote_url: None,
        attempt: 0,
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
        assert!(parse_video_block_html(bad).is_none(), "应拒绝非法 ID: {bad}");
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
        assert_eq!(parse_video_progress_message(bad_msg), None, "应拒绝: {bad_msg}");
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
    std::fs::write(&broken_shebang, b"#!/nonexistent/fullfold/missing_python\nexit 0\n").unwrap();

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
    let mut legacy = base_article("cap_pure", "无封面纯视频", Some("https://x.com/u/status/99"));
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
fn item55_reveal_scroll_delta_brings_partially_clipped_video_into_viewport() {
    use crate::platform::webview::inline_video_reveal_scroll_delta;

    let scroll = ScrollViewportProbe {
        origin: (560.0, 147.5),
        size: (800.0, 646.5),
        scale: 2.0,
        paint_gen: 12,
    };
    // 1) 完整落在视口内：不需要滚动。
    let inside = VideoViewportProbe {
        origin: (619.0, 193.0),
        size: (682.0, 383.0),
        scale: 2.0,
        paint_gen: 12,
    };
    assert_eq!(inline_video_reveal_scroll_delta(inside, scroll), None);

    // 2) 底边露出视口下缘（794.0）外 80px：应返回正增量把整块视频滚进可视区且不顶出上缘。
    let bottom_clipped = VideoViewportProbe {
        origin: (619.0, 491.0),
        size: (682.0, 383.0),
        scale: 2.0,
        paint_gen: 12,
    };
    let dy_down = inline_video_reveal_scroll_delta(bottom_clipped, scroll)
        .expect("底边裁切时应计算向下滚动增量");
    assert!(dy_down >= 80.0, "dy_down={dy_down}");
    let shifted_top = bottom_clipped.origin.1 - dy_down;
    let shifted_bottom = shifted_top + bottom_clipped.size.1;
    assert!(shifted_top >= scroll.origin.1);
    assert!(shifted_bottom <= scroll.origin.1 + scroll.size.1);

    // 3) 顶边裁切在视口上缘之上 40px：应返回负增量把整块视频滚下来且不顶出下缘。
    let top_clipped = VideoViewportProbe {
        origin: (619.0, 107.5),
        size: (682.0, 383.0),
        scale: 2.0,
        paint_gen: 12,
    };
    let dy_up = inline_video_reveal_scroll_delta(top_clipped, scroll)
        .expect("顶边裁切时应计算向上滚动增量");
    assert!(dy_up <= -40.0, "dy_up={dy_up}");
    let shifted_top = top_clipped.origin.1 - dy_up;
    let shifted_bottom = shifted_top + top_clipped.size.1;
    assert!(shifted_top >= scroll.origin.1);
    assert!(shifted_bottom <= scroll.origin.1 + scroll.size.1);

    // 4) 视频本身高于视口或零尺寸探针：返回 None，绝不误滚。
    let too_tall = VideoViewportProbe {
        origin: (619.0, 140.0),
        size: (682.0, 700.0),
        scale: 2.0,
        paint_gen: 12,
    };
    assert_eq!(inline_video_reveal_scroll_delta(too_tall, scroll), None);
    assert_eq!(
        inline_video_reveal_scroll_delta(VideoViewportProbe::default(), scroll),
        None
    );
}

#[::core::prelude::v1::test]
fn item55_inline_play_error_and_autoscroll_state_lifecycle() {
    let mut state = crate::state::video::VideoState::default();
    state.paint_gen = 5;
    state.activate_video("cap_1".into(), "v1".into());
    assert!(state.active_video_autoscroll_pending);
    assert_eq!(state.inline_play_error_for("cap_1", "v1"), None);

    // 写入内嵌播放错误：自动卸载活跃槽位，保留对应槽位错误文案，不串污染其它槽位。
    state.set_inline_play_error("cap_1".into(), "v1".into(), "无法初始化播放器".into());
    assert!(state.active_video.is_none());
    assert!(!state.active_video_autoscroll_pending);
    assert_eq!(
        state.inline_play_error_for("cap_1", "v1").map(|e| e.message.as_str()),
        Some("无法初始化播放器")
    );
    assert_eq!(state.inline_play_error_for("cap_1", "v1").map(|e| e.online), Some(false));
    assert_eq!(state.inline_play_error_for("cap_1", "v2"), None);

    // 再次激活或显式清除时必须清空旧错误并重新武装首帧滚入标记。
    state.activate_video("cap_1".into(), "v1".into());
    assert_eq!(state.inline_play_error_for("cap_1", "v1"), None);
    assert!(state.active_video_autoscroll_pending);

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
fn online_block_action_prefers_local_and_keeps_explicit_download_path() {
    use crate::ui::reader_video_online::{InlineBlockAction, inline_block_action, open_page_url};

    let mut public = ItemVideo {
        id: "v1".to_string(),
        media_url: Some("https://cdn.example.com/a.mp4".to_string()),
        ..Default::default()
    };
    // 本地副本始终优先，即使同时存在公开直链。
    assert_eq!(inline_block_action(true, &public), InlineBlockAction::LocalPlay);
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        assert_eq!(inline_block_action(false, &public), InlineBlockAction::OnlinePlay);
        // 受限/非公网/带凭据/分片流一律不提供在线播放入口，保留原下载语义。
        for bad in [
            None,
            Some("blob:https://example.com/x"),
            Some("file:///tmp/a.mp4"),
            Some("http://10.0.0.8/a.mp4"),
            Some("https://alice:secret@cdn.example.com/a.mp4"),
            Some("https://cdn.example.com/live/a.m3u8"),
        ] {
            public.media_url = bad.map(str::to_string);
            assert_eq!(
                inline_block_action(false, &public),
                InlineBlockAction::DownloadOnly,
                "不可控直链不得启用原位在线播放：{bad:?}"
            );
        }
    }
    public.media_url = None;
    assert_eq!(inline_block_action(false, &public), InlineBlockAction::DownloadOnly);

    // 打开原网页优先视频自身原页，回退条目来源页；非 http(s) 一律不给入口。
    assert_eq!(
        open_page_url(" https://example.com/post/1 ", Some("https://example.com/fallback")).as_deref(),
        Some("https://example.com/post/1")
    );
    assert_eq!(
        open_page_url("", Some("https://example.com/fallback")).as_deref(),
        Some("https://example.com/fallback")
    );
    assert_eq!(open_page_url("javascript:alert(1)", Some("file:///tmp/a")), None);
    assert_eq!(open_page_url("", None), None);
}

#[::core::prelude::v1::test]
fn online_error_state_is_bound_to_video_and_retry_rearms_attempt() {
    let mut state = crate::state::video::VideoState::default();
    state.activate_video("cap_1".into(), "v1".into());
    let first_attempt = state.active_video_attempt;
    assert_eq!(first_attempt, 1);

    state.set_inline_play_error_online("cap_1".into(), "v1".into(), "在线失败".into());
    assert!(state.active_video.is_none(), "在线失败必须卸载活跃播放，避免残留声音");
    let error = state.inline_play_error_for("cap_1", "v1").unwrap();
    assert!(error.online);
    assert_eq!(error.message, "在线失败");
    assert!(state.inline_play_error_for("cap_1", "v2").is_none(), "不得串到同条目其它视频");
    assert!(state.inline_play_error_for("cap_2", "v1").is_none(), "不得串到其它条目");
    assert!(state.downloads.is_empty(), "在线失败不得触发或伪装成下载");

    // 失败卸载后重试激活在线播放：尝试编号递增、旧错误清除；旧尝试的迟到回调会被编号校验拒绝。
    state.activate_video("cap_1".into(), "v1".into());
    assert_eq!(state.active_video_attempt, first_attempt + 1);
    assert!(state.inline_play_error_for("cap_1", "v1").is_none());
    assert!(state.downloads.is_empty());
    // 同一活跃视频再次激活（灯箱放大/缩回）不更换尝试编号，避免强制重载播放页。
    state.activate_video("cap_1".into(), "v1".into());
    assert_eq!(state.active_video_attempt, first_attempt + 1);
    // 卸载后重新点播才开启新的尝试。
    state.deactivate_video();
    state.activate_video("cap_1".into(), "v1".into());
    assert_eq!(state.active_video_attempt, first_attempt + 2);
}

#[::core::prelude::v1::test]
fn download_success_clears_matching_online_error_and_preserves_resume_and_pause() {
    let mut state = crate::state::video::VideoState::default();
    state.activate_video("cap_1".into(), "v1".into());
    let attempt = state.active_video_attempt;
    state.record_progress("v1", 12.5);
    assert!(state.active_should_autoplay(), "初始激活应自动开播");
    state.record_playback_state("v1", true);
    assert!(state.active_video_paused);
    assert!(!state.active_should_autoplay(), "暂停后切本地不得自动续播");
    state.record_playback_state("v2", false);
    assert!(state.active_video_paused, "非活跃视频的暂停事件不得串写");

    // 在线播放中下载完成：转本地保留最新续播点与暂停态，不更换尝试编号、不自动恢复播放。
    state.on_local_video_ready("cap_1", "v1");
    assert_eq!(state.active_video_resume_sec, Some(12.5));
    assert!(state.active_video_paused, "转本地必须保留暂停状态");
    assert_eq!(state.active_video_attempt, attempt);
    assert_eq!(state.active_video, Some(("cap_1".into(), "v1".into())));

    // 在线→本地会因资源变化真实重载一次，但新播放页必须继承暂停态与最新续播点。
    let remote_page = VideoPage {
        video_id: "v1".into(),
        file: String::new(),
        poster: None,
        title: "在线视频".into(),
        autoplay: true,
        resume_ms: None,
        is_gif: false,
        remote_url: Some("https://cdn.example.com/v.mp4".into()),
        attempt,
    };
    let local_page = VideoPage {
        video_id: "v1".into(),
        file: "videos/v1.mp4".into(),
        poster: None,
        title: "在线视频".into(),
        autoplay: state.active_should_autoplay(),
        resume_ms: state
            .active_video_resume_sec
            .map(|sec| (sec * 1000.0).round() as u64),
        is_gif: false,
        remote_url: None,
        attempt,
    };
    assert!(
        !local_page.autoplay,
        "暂停中在线转本地的新播放页不得自动开播"
    );
    assert!(
        crate::platform::webview::video_mount_changed(
            Some("cap_1"),
            Some(&remote_page),
            None,
            "cap_1",
            Some(&local_page),
            None,
        ),
        "在线转本地资源变化必须重载以切到本地文件"
    );
    let html = player_html(&local_page);
    assert!(
        !html.contains(" autoplay") && html.contains("if(false)v.play()"),
        "新页初始不自动播放"
    );
    assert!(html.contains("resumeSec=12.500"), "新页从最新进度续播且不丢点");

    // 旧在线错误只清理匹配的 (item, video)，不误清其它视频，也不自动激活播放。
    state.deactivate_video();
    state.set_inline_play_error_online("cap_1".into(), "v1".into(), "在线失败".into());
    state.on_local_video_ready("cap_1", "v2");
    assert!(state.inline_play_error_for("cap_1", "v1").is_some(), "不得误清其它视频错误");
    state.on_local_video_ready("cap_1", "v1");
    assert!(state.inline_play_error_for("cap_1", "v1").is_none());
    assert!(state.active_video.is_none(), "下载完成不得隐式激活播放");
    assert!(state.downloads.is_empty());
}

#[::core::prelude::v1::test]
fn failed_lightbox_exits_without_implicit_retry_and_keeps_source_error() {
    let mut state = crate::state::video::VideoState::default();
    state.activate_video("cap_1".into(), "v1".into());
    state.lightbox = Some(("cap_1".into(), "v1".into()));
    // 模拟在线失败处理器：先退出失败灯箱，再记录在线错误（卸载活跃槽位）。
    state.clear_lightbox_for("cap_1", "v1");
    assert_eq!(state.lightbox, None, "失败灯箱不得留在空画面");
    state.set_inline_play_error_online("cap_1".into(), "v1".into(), "在线失败".into());
    assert!(state.active_video.is_none());

    // 若失败状态下仍残留灯箱，关闭护栏只退出灯箱、保留错误、不恢复 active_video/不开启新尝试。
    state.lightbox = Some(("cap_1".into(), "v1".into()));
    let attempt = state.active_video_attempt;
    assert!(state.dismiss_failed_lightbox("cap_1", "v1"));
    assert_eq!(state.lightbox, None);
    assert!(state.active_video.is_none(), "关闭失败灯箱不得触发隐式在线重试");
    assert_eq!(state.active_video_attempt, attempt, "不得推进尝试编号发起新请求");
    assert!(state.inline_play_error_for("cap_1", "v1").is_some(), "原网页/重试入口必须保留");

    // 无错误的灯箱不命中失败护栏，照常走原有恢复路径。
    state.lightbox = Some(("cap_1".into(), "v2".into()));
    assert!(!state.dismiss_failed_lightbox("cap_1", "v2"));
    assert!(state.lightbox.is_some());
}

#[::core::prelude::v1::test]
fn download_link_expired_hint_keeps_retry_and_only_offers_valid_source_page() {
    use crate::i18n::{Lang, t, translate_for};
    use crate::ui::reader_video_online::{failure_row_offers_source_page, failure_source_page_url};
    use crate::video_intake::{
        VIDEO_LINK_EXPIRED_HINT, VIDEO_LOGIN_REQUIRED_HINT, download_error_text,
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

    // 失败行入口条件：只有登录提示与链接可能失效提示显示「打开原网页」。
    assert!(failure_row_offers_source_page(&t(VIDEO_LOGIN_REQUIRED_HINT)));
    assert!(failure_row_offers_source_page(&t(VIDEO_LINK_EXPIRED_HINT)));
    assert!(failure_row_offers_source_page(&expired));
    assert!(!failure_row_offers_source_page(&unsupported));
    assert!(!failure_row_offers_source_page(&network));
    assert!(!failure_row_offers_source_page("下载失败：未识别的错误"));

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
    assert_eq!(failure_source_page_url("javascript:alert(1)", None, None), None);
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
