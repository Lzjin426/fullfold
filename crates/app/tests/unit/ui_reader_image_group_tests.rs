use super::{
    GroupClaim, GROUP_GAP_PX, GroupLayout, build_group_index, height_at, layout_image_group,
};
use super::super::hidden_blocks::hidden_group_rewrites;
use super::super::reader_style::{TAG_LINE_FONT_PX, is_tag_line_text, parse_link_card};
use crate::ui::reader_video_group::{VIDEO_GROUP_GAP_PX, VideoRunClaim, build_video_run_index};

/// 与 `build_display_with_prefix` 相同：把连续块后续项替换为隐藏注释。
fn display_with_hidden(markdown: &str) -> String {
    let mut rewrites = hidden_group_rewrites(markdown);
    rewrites.sort_by_key(|rewrite| rewrite.src.start);
    let mut out = markdown.to_string();
    for rewrite in rewrites.into_iter().rev() {
        out.replace_range(rewrite.src, &rewrite.replacement);
    }
    out
}

#[::core::prelude::v1::test]
fn group_layout_matches_image_count_rules() {
    let wide = Some((800.0, 600.0));
    let one = layout_image_group(&[wide], 700.0);
    assert!(one.is_none(), "单图由单图插件渲染，图组只登记 >=2 张");

    let two = layout_image_group(&[wide, wide], 700.0).unwrap();
    let GroupLayout::Pair { cell_w, cell_h } = two else {
        panic!("2 张应并排");
    };
    assert!((cell_w - (700.0 - GROUP_GAP_PX) / 2.0).abs() < 0.01);
    assert!(cell_h > 0.0);

    let three = layout_image_group(&[wide, wide, wide], 700.0).unwrap();
    let GroupLayout::Triple { big_w, small_w, .. } = three else {
        panic!("3 张应为 1 大 + 2 小");
    };
    assert!(big_w > small_w);
    assert!((big_w + GROUP_GAP_PX + small_w - 700.0).abs() < 0.01);

    let four = layout_image_group(&[wide, wide, wide, wide], 700.0).unwrap();
    let GroupLayout::Rows { rows, .. } = four else {
        panic!("4 张应 2x2");
    };
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|(_, cells)| cells.len() == 2));

    let five = layout_image_group(&vec![wide; 5], 700.0).unwrap();
    let GroupLayout::Rows { rows, .. } = five else {
        panic!("5 张应 2 列续排");
    };
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].1.len(), 1);
}

#[::core::prelude::v1::test]
fn group_layout_uses_known_aspect_or_default() {
    assert_eq!(height_at(400.0, Some((1000.0, 500.0))), 200.0);
    assert_eq!(height_at(400.0, None), 300.0);
}

#[::core::prelude::v1::test]
fn consecutive_image_paragraphs_are_grouped_and_single_is_not() {
    let two = concat!(
        "![a](files/inline/a.jpg)\n\n",
        "![b](files/inline/b.jpg)\n\n",
        "正文段落\n\n",
        "![c](files/inline/c.jpg)\n",
    );
    let display = display_with_hidden(two);
    assert_eq!(display.matches("<!--fullfold-hidden-image:").count(), 1);
    let claims = build_group_index(&display);
    assert_eq!(claims.len(), 1, "仅登记整组首段；后续块为隐藏注释");
    let first = claims.values().find_map(|claim| match claim {
        GroupClaim::Run(run) => Some(run),
    });
    let first = first.expect("应识别一个图组");
    assert_eq!(first.images.len(), 2);
    assert_eq!(first.images[0].dest, "files/inline/a.jpg");
    assert_eq!(first.images[1].dest, "files/inline/b.jpg");

    let single = "文本\n\n![only](files/inline/a.jpg)\n";
    assert!(build_group_index(single).is_empty());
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
fn triple_layout_keeps_minimum_small_cell_height_for_extreme_wide_first() {
    let extreme = Some((4000.0, 40.0));
    let layout = layout_image_group(&[extreme, Some((800.0, 600.0)), Some((800.0, 600.0))], 700.0)
        .unwrap();
    let GroupLayout::Triple { big_h, small_h, .. } = layout else {
        panic!("3 张应为 1 大 + 2 小");
    };
    assert!(
        small_h >= super::TRIPLE_MIN_SMALL_H,
        "首图极宽时右侧小格不应被压成 1px"
    );
    assert!((big_h - (small_h * 2.0 + GROUP_GAP_PX)).abs() < 0.01);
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
fn indent_map_hidden_comments_roundtrip_bidirectional_offsets() {
    use crate::ui::reader_pane::IndentMap;
    let orig = concat!(
        "第一段有高亮内容。\n\n",
        "![a](files/inline/a.jpg)\n\n",
        "![b](files/inline/b.jpg)\n\n",
        "结尾段落也有高亮内容。\n",
    );
    let (display, map) = IndentMap::build_display_with_prefix(orig, false, "");
    assert!(display.contains("<!--fullfold-hidden-image:"));
    let tail_src = orig.find("结尾段落").unwrap();
    let tail_range = tail_src..tail_src + "结尾段落".len();
    let tail_disp = map.to_display(tail_range.clone());
    assert_eq!(&display[tail_disp.clone()], "结尾段落");
    assert_eq!(map.to_source(tail_disp), tail_range);
    assert_eq!(display.matches("<!--fullfold-hidden-image:").count(), 1);
    // 隐藏注释本身映射回原始第二个图片段落，首图偏移保持不变。
    let first_src = orig.find("![a]").unwrap();
    let first_disp = map.to_display(first_src..first_src + "![a](files/inline/a.jpg)".len());
    assert_eq!(&display[first_disp.clone()], "![a](files/inline/a.jpg)");
    assert_eq!(map.to_source(first_disp), first_src..first_src + "![a](files/inline/a.jpg)".len());
}
