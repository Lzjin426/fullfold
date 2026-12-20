//! 正文连续媒体排版：普通文章连续多图全部独立交给居中图片插件，连续视频仍成组。

use std::collections::HashMap;

use gpui_kit::component::text::markdown_ast::Node;

use super::IndentMap;
use super::hidden_blocks::hidden_group_rewrites;
use super::reader_style::{TAG_LINE_FONT_PX, is_tag_line_text, parse_link_card};
use crate::ui::reader_video_group::{VIDEO_GROUP_GAP_PX, VideoRunClaim, build_video_run_index};

/// 与 `IndentMap` 相同：把连续视频后续项替换为隐藏注释。
fn display_with_hidden(markdown: &str) -> String {
    let mut rewrites = hidden_group_rewrites(markdown);
    rewrites.sort_by_key(|rewrite| rewrite.src.start);
    let mut out = markdown.to_string();
    for rewrite in rewrites.into_iter().rev() {
        out.replace_range(rewrite.src, &rewrite.replacement);
    }
    out
}

fn parse_root(markdown: &str) -> markdown::mdast::Node {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok())
    .expect("mdast parse")
}

#[::core::prelude::v1::test]
fn consecutive_image_paragraphs_remain_separate_for_centered_plugin() {
    let md = concat!(
        "正文段落\n\n",
        "![a](files/inline/a.jpg)\n\n",
        "![b](files/inline/b.jpg)\n\n",
        "![c](files/inline/c.jpg)\n\n",
        "结尾段落\n",
    );
    let display = display_with_hidden(md);
    assert_eq!(display, md, "连续纯图片段落不得再折叠为隐藏注释/图组网格");
    let (indent_display, map) = IndentMap::build_display(md, false);
    assert_eq!(indent_display, md);
    assert!(map.is_empty());

    let Node::Root(root) = parse_root(&display) else {
        panic!("应为 Root");
    };
    let sizes: HashMap<String, (f32, f32)> = [
        ("files/inline/a.jpg".to_string(), (1200.0, 1800.0)),
        ("files/inline/b.jpg".to_string(), (1600.0, 900.0)),
        ("files/inline/c.jpg".to_string(), (1000.0, 3000.0)),
    ]
    .into_iter()
    .collect();
    let images: Vec<_> = root
        .children
        .iter()
        .filter_map(|node| super::centered_image_data(&sizes, node))
        .collect();
    assert_eq!(images.len(), 3, "连续三张图必须分别保留给 CenteredImagePlugin");
    assert_eq!(images[0].dest, "files/inline/a.jpg");
    assert_eq!(images[1].dest, "files/inline/b.jpg");
    assert_eq!(images[2].dest, "files/inline/c.jpg");
    // 竖版长图与横图都保留各自原始宽高，由居中插件按原比例完整竖排。
    assert_eq!((images[0].width, images[0].height), (Some(1200.0), Some(1800.0)));
    assert_eq!((images[1].width, images[1].height), (Some(1600.0), Some(900.0)));
    assert_eq!((images[2].width, images[2].height), (Some(1000.0), Some(3000.0)));
}

#[::core::prelude::v1::test]
fn consecutive_video_nodes_are_grouped_with_12px_gap() {
    assert_eq!(VIDEO_GROUP_GAP_PX, 12.0);
    let md = concat!(
        "<video data-ff-id=\"v1\" poster=\"files/videos/v1.jpg\"></video>\n\n",
        "<video data-ff-id=\"v2\" poster=\"files/videos/v2.jpg\"></video>\n\n",
        "正文段落\n\n",
        "<video data-ff-id=\"v3\"></video>\n",
    );
    let display = display_with_hidden(md);
    assert_eq!(display.matches("<!--fullfold-hidden-video:").count(), 1);
    let claims = build_video_run_index(&display);
    assert_eq!(claims.len(), 1);
    let run = claims.values().find_map(|claim| match claim {
        VideoRunClaim::Run(run) => Some(run),
    });
    assert_eq!(run.unwrap().len(), 2);
    assert_eq!(run.unwrap()[0].video_id, "v1");
    assert_eq!(run.unwrap()[1].video_id, "v2");
}

#[::core::prelude::v1::test]
fn raw_consecutive_video_nodes_are_grouped_without_hidden_rewrites() {
    let md = concat!(
        "<video data-ff-id=\"raw1\"></video>\n\n",
        "<video data-ff-id=\"raw2\"></video>\n\n",
        "正文段落\n",
    );
    let claims = build_video_run_index(md);
    assert_eq!(claims.len(), 1, "原始连续 <video> 节点也应组成一组");
    let run = claims.values().find_map(|claim| match claim {
        VideoRunClaim::Run(run) => Some(run),
    });
    let run = run.expect("应识别视频组");
    assert_eq!(run.len(), 2);
    assert_eq!(run[0].video_id, "raw1");
    assert_eq!(run[1].video_id, "raw2");
}

#[::core::prelude::v1::test]
fn link_card_parses_x_quote_card_and_rejects_plain_quote() {
    let card = concat!(
        "> **anoma.ly**\n",
        "> **[Darkline — PDFs, handled.](https://anoma.ly/)**\n",
        "> [![preview](https://pbs.twimg.com/media/abc.jpg)](https://anoma.ly/)\n",
    );
    let parsed = parse_link_card(card).expect("外链卡片应命中");
    assert_eq!(parsed.domain, "anoma.ly");
    assert_eq!(parsed.title, "Darkline — PDFs, handled.");
    assert_eq!(parsed.url, "https://anoma.ly/");
    assert_eq!(parsed.image.as_deref(), Some("https://pbs.twimg.com/media/abc.jpg"));

    let quoted = concat!(
        "> **引用 Author (@handle)** · 2026-12-05 · [查看原帖](https://x.com/a/status/1)\n",
        "> 引用正文\n",
    );
    assert!(parse_link_card(quoted).is_none());
    assert!(parse_link_card("> 普通引用\n> 第二行").is_none());
}

#[::core::prelude::v1::test]
fn trailing_tag_line_is_detected_with_secondary_font_size() {
    assert!(is_tag_line_text("#插画 #摄影 #设计"));
    assert!(!is_tag_line_text("#话题 普通文字"));
    assert!(!is_tag_line_text("正文里的 #话题"));
    assert!(TAG_LINE_FONT_PX <= 14.0);
}

#[::core::prelude::v1::test]
fn indent_map_hides_only_videos_and_keeps_images_roundtrip() {
    let orig = concat!(
        "第一段有高亮内容。\n\n",
        "<video data-ff-id=\"v1\"></video>\n\n",
        "<video data-ff-id=\"v2\"></video>\n\n",
        "![a](files/inline/a.jpg)\n\n",
        "![b](files/inline/b.jpg)\n\n",
        "结尾段落也有高亮内容。\n",
    );
    let (display, map) = IndentMap::build_display_with_prefix(orig, false, "");
    assert!(display.contains("<!--fullfold-hidden-video:"));
    assert!(!display.contains("<!--fullfold-hidden-image:"));
    assert_eq!(display.matches("![a](files/inline/a.jpg)").count(), 1);
    assert_eq!(display.matches("![b](files/inline/b.jpg)").count(), 1);
    let tail_src = orig.find("结尾段落").unwrap();
    let tail_range = tail_src..tail_src + "结尾段落".len();
    let tail_disp = map.to_display(tail_range.clone());
    assert_eq!(&display[tail_disp.clone()], "结尾段落");
    assert_eq!(map.to_source(tail_disp), tail_range);
    let first_src = orig.find("![a]").unwrap();
    let first_range = first_src..first_src + "![a](files/inline/a.jpg)".len();
    let first_disp = map.to_display(first_range.clone());
    assert_eq!(&display[first_disp.clone()], "![a](files/inline/a.jpg)");
    assert_eq!(map.to_source(first_disp), first_range);
}

#[::core::prelude::v1::test]
fn indent_map_empty_and_pure_image_boundaries() {
    let (display, map) = IndentMap::build_display("", false);
    assert_eq!(display, "");
    assert!(map.is_empty());
    assert_eq!(map.to_display(0..0), 0..0);
    assert_eq!(map.to_source(0..0), 0..0);

    let (display, map) = IndentMap::build_display("", true);
    assert_eq!(display, "");
    assert!(map.is_empty());

    let marker = super::social::SOCIAL_DECK_MARKER;
    let (display, map) =
        IndentMap::build_display_with_prefix_and_leading("", false, "", marker);
    assert_eq!(display, marker);
    assert_eq!(map.to_source(0..display.len()), 0..0);

    let pure = "![长图](files/long.png)";
    for indent in [false, true] {
        let (display, map) = IndentMap::build_display(pure, indent);
        assert_eq!(display, pure, "纯图片正文不插入首行缩进");
        assert!(map.is_empty());
        let range = 0..pure.len();
        let disp = map.to_display(range.clone());
        assert_eq!(&display[disp.clone()], pure);
        assert_eq!(map.to_source(disp), range);
    }
    let (display, map) =
        IndentMap::build_display_with_prefix_and_leading(pure, true, "", marker);
    assert!(display.starts_with(marker));
    let disp = map.to_display(0..pure.len());
    assert_eq!(&display[disp.clone()], pure);
    assert_eq!(map.to_source(disp), 0..pure.len());
}

#[::core::prelude::v1::test]
fn indent_map_first_line_image_and_indent_prefix_roundtrip() {
    let md = "![首行图](files/first.png)\n\n正文段落有高亮。\n\n第二段也有高亮。\n";
    for indent in [false, true] {
        let (display, map) = IndentMap::build_display(md, indent);
        assert!(display.starts_with("![首行图](files/first.png)"));
        for needle in ["![首行图](files/first.png)", "正文段落有高亮", "第二段也有高亮"] {
            let start = md.find(needle).unwrap();
            let src = start..start + needle.len();
            let disp = map.to_display(src.clone());
            assert_eq!(&display[disp.clone()], needle, "indent={indent} needle={needle}");
            assert_eq!(map.to_source(disp), src, "indent={indent} needle={needle}");
        }
        if indent {
            assert!(display.contains("　　正文段落有高亮"), "{display}");
            assert!(display.contains("　　第二段也有高亮"), "{display}");
            assert!(
                !display.contains("　　![首行图]"),
                "首行即图片不得被插入缩进前缀：{display}"
            );
        } else {
            assert!(!display.contains("　　"));
        }
    }

    let marker = super::social::SOCIAL_DECK_MARKER;
    let video_prefix = "<video data-ff-id=\"v0\"></video>\n\n";
    let text_md = "第一段有高亮。\n\n第二段也有高亮。\n";
    let (display, map) = IndentMap::build_display_with_prefix_and_leading(
        text_md,
        true,
        video_prefix,
        marker,
    );
    assert!(display.starts_with(marker));
    assert!(display[marker.len()..].starts_with(video_prefix));
    assert!(display.contains("　　第一段有高亮。"), "{display}");
    for needle in ["第一段有高亮", "第二段也有高亮"] {
        let start = text_md.find(needle).unwrap();
        let src = start..start + needle.len();
        let disp = map.to_display(src.clone());
        assert_eq!(&display[disp.clone()], needle);
        assert_eq!(map.to_source(disp), src);
    }
    let (display, map) = IndentMap::build_display_with_prefix_and_leading(
        md,
        true,
        "",
        marker,
    );
    assert!(display.starts_with(marker));
    assert!(display[marker.len()..].starts_with("![首行图](files/first.png)"));
    for needle in ["正文段落有高亮", "第二段也有高亮"] {
        let start = md.find(needle).unwrap();
        let src = start..start + needle.len();
        let disp = map.to_display(src.clone());
        assert_eq!(&display[disp.clone()], needle);
        assert_eq!(map.to_source(disp), src);
    }
}
