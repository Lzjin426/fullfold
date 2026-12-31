use std::collections::HashMap;

use super::native_doc::{
    InlineSpan, ListBlock, ListItemBlock, NativeBlock, NativeDocument, build_native_document,
    build_native_document_at,
};
use super::native_layout::{
    BODY_LINE_H, BODY_SIZE, CAPTION_SIZE, CONTENT_BOTTOM, CONTENT_H, CONTENT_TOP, CONTENT_W,
    CODE_SIZE, FOOTER_BASELINE_Y, FOOTER_SIZE, MARGIN_BOTTOM, MARGIN_SIDE, MARGIN_TOP, MAX_PAGES,
    META_SIZE, PAGE_H, PAGE_W, TITLE_SIZE, body_font_choice, body_font_family_keyword,
    body_postscript, body_postscript_candidates, bounded_write_fits, check_page_limit,
    choose_video_link, content_page_top, data_url_decoded_len, decode_data_url,
    figure_needs_split, fit_image_within, font_name_matches_family, footer_domain,
    footer_page_label, heading_metrics, mono_postscript, mono_postscript_candidates,
    prepare_image_budget, should_attempt_tight, should_compact_sparse_tail, split_line_count,
    split_row_lines, ui_postscript, ui_postscript_candidates, underline_rgb,
    video_card_needs_split,
};
use super::palette::{
    CODE_BG, INLINE_CODE_BG, NOTE_BG, NOTE_BORDER, PAPER_WHITE, PRINT_BODY, PRINT_CAPTION,
    PRINT_CODE, PRINT_FOOTER, PRINT_INK, PRINT_LINK, PRINT_MISSING, PRINT_MUTED, PRINT_NOTE,
    PRINT_QUOTE, PRINT_TITLE, Rgb, TABLE_BORDER, TABLE_HEAD_BG, VIDEO_BG,
};
use std::time::{Duration, Instant};
use super::{
    PdfDocument, PdfImageAsset, PdfVideoAsset, source_domain,
};
use fullfold_core::Highlight;
use fullfold_core::highlight::{HIGHLIGHT_COLORS, HighlightStyle};

fn highlight(start: usize, end: usize, quote: &str, color: &str, note: &str) -> Highlight {
    Highlight {
        id: format!("hl_{start}"),
        start,
        end,
        quote: quote.to_string(),
        color: color.to_string(),
        style: HighlightStyle::Highlight,
        note: note.to_string(),
        created_at: 0,
        prefix: String::new(),
        suffix: String::new(),
    }
}

fn sample_doc<'a>(
    body: &'a str,
    highlights: &'a [Highlight],
    include: bool,
    videos: &'a HashMap<String, PdfVideoAsset>,
) -> PdfDocument<'a> {
    PdfDocument {
        title: "把山路折进一张纸",
        author: Some("林遥"),
        published_at: Some("2026-10-18"),
        source_url: Some("https://field.example.org/shanxing"),
        body_markdown: body,
        note: "",
        highlights,
        include_highlights: include,
        font_family: Some("Songti SC"),
        font_preset: "serif",
        cover_key: None,
        video_assets: videos,
    }
}

fn empty_videos() -> &'static HashMap<String, PdfVideoAsset> {
    static EMPTY: std::sync::LazyLock<HashMap<String, PdfVideoAsset>> =
        std::sync::LazyLock::new(HashMap::new);
    &EMPTY
}

#[test]
fn layout_constants_match_sample_and_css() {
    assert!((PAGE_W - 595.28).abs() < 0.02);
    assert!((PAGE_H - 841.89).abs() < 0.02);
    assert!((MARGIN_TOP - 62.36).abs() < 0.05);
    assert!((MARGIN_SIDE - 79.37).abs() < 0.05);
    assert!((MARGIN_BOTTOM - 56.69).abs() < 0.05);
    assert!((CONTENT_W - 436.54).abs() < 0.05);
    assert!((CONTENT_H - 722.83).abs() < 0.05);
    assert_eq!(BODY_SIZE, 12.0);
    assert_eq!(BODY_LINE_H, 22.0);
    assert_eq!(TITLE_SIZE, 26.0);
    assert_eq!(META_SIZE, 9.0);
    assert_eq!(CAPTION_SIZE, 9.0);
    assert_eq!(CODE_SIZE, 10.0);
    assert_eq!(FOOTER_SIZE, 9.0);
    assert_eq!(PRINT_INK, Rgb(0x11, 0x11, 0x11));
    assert_eq!(PRINT_BODY, PRINT_INK);
    assert_eq!(PRINT_TITLE, Rgb(0x0d, 0x0d, 0x0d));
    assert_eq!(PRINT_MUTED, Rgb(0x40, 0x40, 0x40));
    assert_eq!(PRINT_FOOTER, PRINT_MUTED);
    assert_eq!(PRINT_LINK, Rgb(0x14, 0x5c, 0x55));
    assert_eq!(PRINT_MISSING, PRINT_MUTED);
    assert_eq!(PRINT_CAPTION, PRINT_INK);
    assert_eq!(PRINT_QUOTE, PRINT_INK);
    assert_eq!(PRINT_CODE, PRINT_INK);
    assert_eq!(PRINT_NOTE, PRINT_INK);
    assert_eq!(PAPER_WHITE, Rgb(0xff, 0xff, 0xff));
    assert_eq!(TABLE_BORDER, Rgb(0xd5, 0xdd, 0xd9));
    assert_eq!(TABLE_HEAD_BG, CODE_BG);
    assert_eq!(VIDEO_BG, NOTE_BG);
    assert_eq!(NOTE_BORDER, Rgb(0xb8, 0xc7, 0xc1));
    assert_eq!(INLINE_CODE_BG, Rgb(0xee, 0xf1, 0xf0));
    assert!(FOOTER_BASELINE_Y > 0.0 && FOOTER_BASELINE_Y < MARGIN_BOTTOM);
    assert_eq!(heading_metrics(2), (15.0, 22.5, 18.0, 9.0));
    assert_eq!(heading_metrics(3), (13.5, 20.25, 15.0, 7.0));
}

#[test]
fn footer_domain_and_page_label_fallback() {
    assert_eq!(footer_page_label(1, 3), "1 / 3");
    assert_eq!(footer_page_label(12, 12), "12 / 12");
    assert_eq!(
        footer_domain(Some("https://www.field.example.org/shanxing?x=1")),
        "field.example.org"
    );
    assert_eq!(footer_domain(None), crate::i18n::t("本地剪藏"));
    assert_eq!(footer_domain(Some("")), crate::i18n::t("本地剪藏"));
    assert_eq!(source_domain("https://field.example.org/a").as_deref(), Some("field.example.org"));
}

#[test]
fn font_mapping_and_highlight_colors() {
    assert_eq!(body_font_choice("sans", Some("Songti SC")), super::native_layout::BodyFontChoice::Serif);
    assert_eq!(body_font_choice("sans", Some("PingFang SC")), super::native_layout::BodyFontChoice::Sans);
    assert_eq!(body_font_choice("serif", None), super::native_layout::BodyFontChoice::Serif);
    assert_eq!(body_font_choice("kai", None), super::native_layout::BodyFontChoice::Kai);
    assert_eq!(body_font_choice("round", None), super::native_layout::BodyFontChoice::Round);
    assert_eq!(body_font_choice("sans", Some("Microsoft YaHei")), super::native_layout::BodyFontChoice::Sans);
    assert_eq!(body_font_choice("serif", Some("Some Unknown")), super::native_layout::BodyFontChoice::Serif);
    assert_eq!(body_font_choice("sans", Some("Kaiti SC")), super::native_layout::BodyFontChoice::Kai);
    assert_eq!(body_font_choice("sans", Some("STKaitiSC-Regular")), super::native_layout::BodyFontChoice::Kai);
    assert_eq!(body_font_choice("sans", Some("Yuanti SC")), super::native_layout::BodyFontChoice::Round);
    assert_eq!(body_font_choice("sans", Some("STYuanti-SC-Regular")), super::native_layout::BodyFontChoice::Round);
    assert_eq!(body_font_choice("sans", Some("STSongti-SC-Bold")), super::native_layout::BodyFontChoice::Serif);
    assert_eq!(
        body_postscript(super::native_layout::BodyFontChoice::Serif, false, false),
        "STSongti-SC-Regular"
    );
    assert_eq!(
        body_postscript(super::native_layout::BodyFontChoice::Serif, true, false),
        "STSongti-SC-Bold"
    );
    assert_eq!(
        body_postscript(super::native_layout::BodyFontChoice::Kai, false, false),
        "STKaitiSC-Regular"
    );
    assert_eq!(
        body_postscript(super::native_layout::BodyFontChoice::Kai, true, false),
        "STKaitiSC-Bold"
    );
    assert_eq!(
        body_postscript(super::native_layout::BodyFontChoice::Round, false, false),
        "STYuanti-SC-Regular"
    );
    assert_eq!(
        body_postscript(super::native_layout::BodyFontChoice::Round, true, false),
        "STYuanti-SC-Bold"
    );
    assert_eq!(body_postscript(super::native_layout::BodyFontChoice::Sans, false, false), "PingFangSC-Regular");
    assert_eq!(body_postscript(super::native_layout::BodyFontChoice::Sans, true, false), "PingFangSC-Semibold");
    assert_eq!(ui_postscript(600), "PingFangSC-Semibold");
    assert_eq!(ui_postscript(500), "PingFangSC-Medium");
    assert_eq!(ui_postscript(0), "PingFangSC-Regular");
    assert_eq!(mono_postscript(false), "Menlo-Regular");
    assert_eq!(mono_postscript(true), "Menlo-Bold");
    for color in HIGHLIGHT_COLORS {
        let rgb = underline_rgb(color.key);
        let mix = |ch: u32| (ch as f32 * 0.55 + 255.0 * 0.45).round() as u8;
        assert_eq!(rgb.0, mix((color.light_line >> 16) & 0xff));
        assert_eq!(rgb.1, mix((color.light_line >> 8) & 0xff));
        assert_eq!(rgb.2, mix(color.light_line & 0xff));
    }
    assert_ne!(underline_rgb("yellow"), underline_rgb("green"));
}

#[test]
fn pagination_avoids_orphans_widows_and_sparse_tail() {
    assert_eq!(split_line_count(5, 4, 2, 2), 3);
    assert_eq!(split_line_count(5, 3, 2, 2), 3);
    assert_eq!(split_line_count(3, 2, 2, 2), 0);
    assert_eq!(split_line_count(2, 1, 2, 2), 0);
    assert_eq!(split_line_count(4, 2, 2, 2), 2);
    assert_eq!(split_line_count(10, 10, 2, 2), 10);
    assert_eq!(split_line_count(10, 0, 2, 2), 0);
    assert_eq!(split_line_count(0, 5, 2, 2), 0);
    assert!(should_compact_sparse_tail(60.0, CONTENT_H));
    assert!(!should_compact_sparse_tail(200.0, CONTENT_H));
    assert!(!should_compact_sparse_tail(0.0, CONTENT_H));
    assert!(check_page_limit(1).is_ok());
    assert!(check_page_limit(MAX_PAGES).is_ok());
    assert!(check_page_limit(MAX_PAGES + 1).is_err());
    assert!(check_page_limit(0).is_err());
}

#[test]
fn image_fit_and_link_selection() {
    let (w, h) = fit_image_within(463, 720, CONTENT_W, 265.0);
    assert!((h - 265.0).abs() < 0.01);
    assert!((w - 463.0 * 265.0 / 720.0).abs() < 0.01);
    let (w, h) = fit_image_within(1130, 754, CONTENT_W, 430.0);
    assert!((w - CONTENT_W).abs() < 0.01);
    assert!((h - CONTENT_W * 754.0 / 1130.0).abs() < 0.01);
    let (w, h) = fit_image_within(640, 360, 414.0, 265.0);
    assert!((w - 414.0).abs() < 0.01);
    assert!((h - 414.0 * 360.0 / 640.0).abs() < 0.01);
    assert_eq!(fit_image_within(0, 10, 100.0, 100.0), (0.0, 0.0));
    assert_eq!(
        choose_video_link(&["", "ftp://no", "https://example.org/v?id=1"]),
        "https://example.org/v?id=1"
    );
    assert_eq!(choose_video_link(&["javascript:alert(1)", "http://bad url"]), "");
}

#[test]
fn data_url_base64_decodes_png_and_jpeg_payloads() {
    let (mime, bytes) = decode_data_url("data:image/png;base64,aGVsbG8=").unwrap();
    assert_eq!(mime, "image/png");
    assert_eq!(bytes, b"hello");
    let (mime, bytes) = decode_data_url("data:image/jpeg;base64,UE9SVA==").unwrap();
    assert_eq!(mime, "image/jpeg");
    assert_eq!(bytes, b"PORT");
    assert!(decode_data_url("data:image/png;base64,abcde").is_none());
    assert!(decode_data_url("not-a-data-url").is_none());
    assert!(decode_data_url("data:image/png,raw").is_none());
}

#[test]
fn native_document_builds_blocks_highlights_and_summary_toggle() {
    let body = "# 把山路折进一张纸\n\n我把地图折小了一半。露在外面的只剩最近的一个弯。\n\n![图 01　山脊下的小路。](files/inline/hero.jpg)\n\n## 树根旁的记号\n\n**粗体** 和 `code` 与 [链接](https://example.org/x)\n\n```rust\nlet x = 1 < 2;\n```\n";
    let q = "我把地图折小了一半。";
    let start = body.find(q).unwrap();
    let highlights = vec![highlight(start, start + q.len(), q, "yellow", "把下一段路折到最外面。")];
    let mut images = HashMap::new();
    images.insert(
        "files/inline/hero.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,AAAA".to_string(),
            width: 1130,
            height: 754,
        },
    );
    let doc = sample_doc(body, &highlights, true, empty_videos());
    let native = build_native_document(&doc, &images);
    assert_eq!(native.domain, "field.example.org");
    assert_eq!(native.title, "把山路折进一张纸");
    assert!(matches!(native.blocks[0], NativeBlock::Eyebrow(_)));
    assert!(matches!(native.blocks[1], NativeBlock::Title(_)));
    assert!(matches!(native.blocks[2], NativeBlock::Meta(_)));
    assert!(native.blocks.iter().any(|b| matches!(b, NativeBlock::Figure(f) if !f.portrait && f.alt.contains("山脊下的小路"))));
    assert!(native.blocks.iter().any(|b| matches!(b, NativeBlock::Heading { level: 2, text } if text == "树根旁的记号")));
    assert!(native.blocks.iter().any(|b| matches!(b, NativeBlock::CodeBlock { lang, text } if lang == "rust" && text == "let x = 1 < 2;")));
    let para_spans: Vec<&InlineSpan> = native
        .blocks
        .iter()
        .filter_map(|b| match b {
            NativeBlock::Paragraph(spans) => Some(spans.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(para_spans.iter().any(|s| s.highlight.as_deref() == Some("yellow")));
    assert!(para_spans.iter().any(|s| s.bold && s.text.contains("粗体")));
    assert!(para_spans.iter().any(|s| s.code && s.text == "code"));
    assert!(para_spans.iter().any(|s| s.link.as_deref() == Some("https://example.org/x")));
    // 重复一级标题被遮掉，不产生第二个标题块。
    assert_eq!(native.blocks.iter().filter(|b| matches!(b, NativeBlock::Heading { .. })).count(), 1);
    assert!(matches!(native.blocks.iter().rev().nth(1), Some(NativeBlock::PageBreak)));
    let summary = native.blocks.iter().find_map(|b| match b {
        NativeBlock::Summary(s) => Some(s),
        _ => None,
    }).expect("summary");
    assert_eq!(summary.title, crate::i18n::t("高亮与批注"));
    assert_eq!(summary.items.len(), 1);
    assert_eq!(summary.items[0].label, crate::i18n::t("文首"));
    assert_eq!(summary.items[0].meta, "第 1 段");
    assert_eq!(summary.items[0].color, "yellow");

    let doc_off = sample_doc(body, &highlights, false, empty_videos());
    let native_off = build_native_document(&doc_off, &images);
    assert!(!native_off.blocks.iter().any(|b| matches!(b, NativeBlock::Summary(_) | NativeBlock::PageBreak)));
    let has_hl = native_off.blocks.iter().any(|b| match b {
        NativeBlock::Paragraph(spans) => spans.iter().any(|s| s.highlight.is_some()),
        _ => false,
    });
    assert!(!has_hl);
}

#[test]
fn native_document_degrades_video_iframe_audio_and_table_list_quote() {
    let body = "> 引用段落\n\n- 第一项\n- 第二项\n\n| 名称 | 说明 |\n| --- | --- |\n| 甲 | 乙 |\n\n<video data-ff-id=\"v0\" poster=\"files/videos/v0.jpg\"></video>\n\n<iframe src=\"https://video.example.org/embed/42\"></iframe>\n\n<audio src=\"https://example.org/a.mp3\"></audio>\n";
    let mut images = HashMap::new();
    images.insert(
        "files/videos/v0.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,VklERU8=".to_string(),
            width: 640,
            height: 360,
        },
    );
    let mut videos = HashMap::new();
    videos.insert(
        "v0".to_string(),
        PdfVideoAsset {
            link: "https://example.org/post/1".to_string(),
            poster_key: Some("files/videos/v0.jpg".to_string()),
        },
    );
    let doc = sample_doc(body, &[], false, &videos);
    let native: NativeDocument = build_native_document(&doc, &images);
    let text_dump = format!("{:?}", native.blocks);
    assert!(!text_dump.contains("<video"));
    assert!(!text_dump.contains("<iframe"));
    assert!(native.blocks.iter().any(|b| matches!(b, NativeBlock::BlockQuote(_))));
    assert!(native.blocks.iter().any(|b| matches!(b, NativeBlock::List(l) if !l.ordered && l.items.len() == 2)));
    assert!(native.blocks.iter().any(|b| matches!(b, NativeBlock::Table(t) if t.head.len() == 1 && t.rows.len() == 1)));
    let cards: Vec<&super::native_doc::VideoCardBlock> = native.blocks.iter().filter_map(|b| match b {
        NativeBlock::VideoCard(c) => Some(c),
        _ => None,
    }).collect();
    assert_eq!(cards.len(), 2);
    assert!(cards[0].poster.is_some());
    assert_eq!(cards[0].link.as_deref(), Some("https://example.org/post/1"));
    assert!(cards[0].prefix.contains("视频未嵌入 PDF"));
    assert_eq!(cards[1].link.as_deref(), Some("https://video.example.org/embed/42"));
    assert!(cards[1].poster.is_none());
    assert!(text_dump.contains("嵌入内容未包含在 PDF 中"));
}

#[test]
fn native_document_keeps_raw_html_image_and_strips_scripts() {
    let body = "<img src=\"files/inline/raw.jpg\" alt=\"原始图片\"><script>alert(1)</script>";
    let mut images = HashMap::new();
    images.insert(
        "files/inline/raw.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,UkFX".to_string(),
            width: 300,
            height: 600,
        },
    );
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &images);
    let dump = format!("{:?}", native.blocks);
    assert!(!dump.contains("alert"));
    assert!(native.blocks.iter().any(|b| matches!(
        b,
        NativeBlock::Figure(f) if f.portrait && f.alt == "原始图片"
    )));
}

fn dump_blocks(blocks: &[NativeBlock]) -> String {
    format!("{blocks:?}")
}

fn item_paragraph_texts(item: &super::native_doc::ListItem) -> Vec<String> {
    item.blocks
        .iter()
        .filter_map(|b| match b {
            ListItemBlock::Paragraph(spans) => {
                Some(spans.iter().map(|s| s.text.as_str()).collect::<String>())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn nested_lists_preserve_outer_inner_and_following_paragraph() {
    let body = "- outer a\n  - inner b\n  - inner c\n- outer d\n\nsecond paragraph";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let list = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("top-level list");
    assert!(!list.ordered);
    assert_eq!(list.items.len(), 2, "outer items must be preserved");
    assert_eq!(item_paragraph_texts(&list.items[0]), vec!["outer a"]);
    let nested = list.items[0]
        .blocks
        .iter()
        .find_map(|b| match b {
            ListItemBlock::List(nested) => Some(nested),
            _ => None,
        })
        .expect("nested list attached to outer a");
    assert_eq!(nested.items.len(), 2);
    assert_eq!(item_paragraph_texts(&nested.items[0]), vec!["inner b"]);
    assert_eq!(item_paragraph_texts(&nested.items[1]), vec!["inner c"]);
    assert_eq!(item_paragraph_texts(&list.items[1]), vec!["outer d"]);
    let paragraphs: Vec<String> = native
        .blocks
        .iter()
        .filter_map(|b| match b {
            NativeBlock::Paragraph(spans) => {
                Some(spans.iter().map(|s| s.text.as_str()).collect::<String>())
            }
            _ => None,
        })
        .collect();
    assert!(paragraphs.iter().any(|p| p.trim() == "second paragraph"));
    assert!(!dump_blocks(&native.blocks).contains("outer dsecond"));
}

#[test]
fn task_lists_ordered_start_nested_and_loose_multi_paragraph_items() {
    let body = "3. third\n4. fourth\n\n分开一\n\n- [x] done task\n- [ ] open task\n\n分开二\n\n- loose one\n\n  second paragraph of loose\n\n分开三\n\n- outer\n  1. step one\n  2. step two\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let lists: Vec<&super::native_doc::ListBlock> = native
        .blocks
        .iter()
        .filter_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .collect();
    assert!(lists.iter().any(|l| l.ordered && l.start == 3 && l.items.len() == 2));
    let tasks = lists
        .iter()
        .find(|l| l.items.len() == 2 && l.items.iter().all(|i| i.task.is_some()))
        .expect("task list");
    assert_eq!(tasks.items[0].task, Some(true));
    assert_eq!(tasks.items[1].task, Some(false));
    for item in &tasks.items {
        for text in item_paragraph_texts(item) {
            assert!(!text.contains('☑') && !text.contains('☐'), "task marker leaked: {text}");
        }
    }
    let loose = lists
        .iter()
        .find(|l| l.items.iter().any(|i| item_paragraph_texts(i).iter().any(|t| t.contains("loose one"))))
        .expect("loose list");
    assert_eq!(item_paragraph_texts(&loose.items[0]).len(), 2);
    assert!(item_paragraph_texts(&loose.items[0])
        .iter()
        .any(|t| t.contains("second paragraph of loose")));
    let nested_ordered = lists
        .iter()
        .flat_map(|l| l.items.iter())
        .flat_map(|i| i.blocks.iter())
        .find_map(|b| match b {
            ListItemBlock::List(l) if l.ordered && l.start == 1 => Some(l),
            _ => None,
        })
        .expect("nested ordered list");
    assert_eq!(nested_ordered.items.len(), 2);
    assert_eq!(item_paragraph_texts(&nested_ordered.items[0]), vec!["step one"]);
}

#[test]
fn inline_linked_and_raw_html_images_render_as_real_figures() {
    let body = "文字前 ![图注](files/inline/hero.jpg) 文字后\n\n[![链接图](files/inline/forest.jpg)](https://example.org/x)\n\n<p>原始前 <a href=\"https://example.org/y\"><img src=\"files/inline/hero.jpg\" alt=\"行内原始图\"></a> 原始后</p>\n";
    let mut images = HashMap::new();
    images.insert(
        "files/inline/hero.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,SEVSTw==".to_string(),
            width: 1818,
            height: 1213,
        },
    );
    images.insert(
        "forest.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,Rk9SRVNU".to_string(),
            width: 463,
            height: 720,
        },
    );
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &images);
    let figures: Vec<&super::native_doc::FigureBlock> = native
        .blocks
        .iter()
        .filter_map(|b| match b {
            NativeBlock::Figure(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(figures.iter().any(|f| f.alt == "图注" && !f.portrait && f.link.is_none()));
    assert!(figures
        .iter()
        .any(|f| f.alt == "链接图" && f.portrait && f.link.as_deref() == Some("https://example.org/x")));
    assert!(figures
        .iter()
        .any(|f| f.alt == "行内原始图" && f.link.as_deref() == Some("https://example.org/y")));
    // 上下文顺序：文字前 → 图 → 文字后。
    let before = native.blocks.iter().position(|b| match b {
        NativeBlock::Paragraph(spans) => spans.iter().any(|s| s.text.contains("文字前")),
        _ => false,
    });
    let fig = native.blocks.iter().position(|b| matches!(b, NativeBlock::Figure(f) if f.alt == "图注"));
    let after = native.blocks.iter().position(|b| match b {
        NativeBlock::Paragraph(spans) => spans.iter().any(|s| s.text.contains("文字后")),
        _ => false,
    });
    assert!(before.is_some() && fig.is_some() && after.is_some());
    assert!(before < fig && fig < after);
    assert!(!dump_blocks(&native.blocks).contains("![图注]"));
}

#[test]
fn safety_budget_rows_images_timeout_and_tight_skip_helpers() {
    assert_eq!(split_row_lines(100, 42), vec![(0, 42), (42, 42), (84, 16)]);
    assert_eq!(split_row_lines(5, 42), vec![(0, 5)]);
    assert!(split_row_lines(0, 42).is_empty());
    let covered: usize = split_row_lines(137, 30).iter().map(|(_, n)| *n).sum();
    assert_eq!(covered, 137);
    assert!(figure_needs_split(430.0, 400.0, CONTENT_H));
    assert!(!figure_needs_split(291.0, 20.0, CONTENT_H));
    assert!(video_card_needs_split(265.0, 600.0, CONTENT_H));
    assert!(!video_card_needs_split(240.0, 28.0, CONTENT_H));
    assert!(bounded_write_fits(100, 20, 120));
    assert!(!bounded_write_fits(100, 21, 120));
    assert!(!bounded_write_fits(usize::MAX, 1, 120));
    assert_eq!(data_url_decoded_len("data:image/png;base64,aGVsbG8="), Some(5));
    let mut images = HashMap::new();
    for key in ["files/inline/a.png", "a.png"] {
        images.insert(
            key.to_string(),
            PdfImageAsset {
                data_url: "data:image/png;base64,aGVsbG8=".to_string(),
                width: 1,
                height: 1,
            },
        );
    }
    assert_eq!(prepare_image_budget(&images, 5).unwrap(), 5);
    assert!(prepare_image_budget(&images, 4).unwrap_err().contains("上限"));
    assert!(should_attempt_tight(Duration::from_secs(10), 25, 8));
    assert!(!should_attempt_tight(Duration::from_secs(18), 25, 8));
    let doc = sample_doc("正文", &[], false, empty_videos());
    let expired = Instant::now() - Duration::from_secs(40);
    let err = build_native_document_at(&doc, &HashMap::new(), expired).unwrap_err();
    assert!(err.contains("超时"), "err={err}");
}

#[test]
fn raw_html_nested_list_preserves_structure() {
    let body = "<ul><li>outer<ul><li>inner</li></ul></li></ul>";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let list = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("raw html list");
    assert_eq!(list.items.len(), 1);
    assert_eq!(item_paragraph_texts(&list.items[0]), vec!["outer"]);
    let nested = list.items[0]
        .blocks
        .iter()
        .find_map(|b| match b {
            ListItemBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("nested raw html list");
    assert_eq!(nested.items.len(), 1);
    assert_eq!(item_paragraph_texts(&nested.items[0]), vec!["inner"]);
}

fn spans_text(spans: &[InlineSpan]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect::<String>()
}

fn paragraph_texts(blocks: &[NativeBlock]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|b| match b {
            NativeBlock::Paragraph(spans) => Some(spans_text(spans)),
            _ => None,
        })
        .collect()
}

#[test]
fn multiline_raw_html_blocks_preserve_list_table_quote_and_video_card() {
    let body = "开头段落\n\n<ul>\n<li>outer\n<ul>\n<li>inner</li>\n</ul>\n</li>\n<li>second</li>\n</ul>\n\n<table>\n<tr><th>H1</th><th>H2</th></tr>\n<tr><td>A</td><td>B</td></tr>\n</table>\n\n<blockquote>\n<p>quote line</p>\n</blockquote>\n\n<figure class=\"video-card\">\n<img src=\"files/inline/hero.jpg\" alt=\"视频封面\">\n<figcaption>视频未嵌入 PDF · 原文视频链接：<a href=\"https://example.org/v\">https://example.org/v</a></figcaption>\n</figure>\n\n结尾段落";
    let mut images = HashMap::new();
    images.insert(
        "files/inline/hero.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,SEVSTw==".to_string(),
            width: 1818,
            height: 1213,
        },
    );
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &images);
    let list = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("multiline raw HTML list");
    assert_eq!(list.items.len(), 2);
    assert!(item_paragraph_texts(&list.items[0])
        .iter()
        .any(|t| t.trim() == "outer"));
    let nested = list.items[0]
        .blocks
        .iter()
        .find_map(|b| match b {
            ListItemBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("nested multiline raw HTML list");
    assert_eq!(nested.items.len(), 1);
    assert!(item_paragraph_texts(&nested.items[0])
        .iter()
        .any(|t| t.trim() == "inner"));
    assert!(item_paragraph_texts(&list.items[1])
        .iter()
        .any(|t| t.trim() == "second"));
    let table = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::Table(t) => Some(t),
            _ => None,
        })
        .expect("multiline raw HTML table");
    assert_eq!(table.head.len(), 1);
    assert_eq!(table.rows.len(), 1);
    assert_eq!(spans_text(&table.head[0][0]).trim(), "H1");
    assert_eq!(spans_text(&table.rows[0][1]).trim(), "B");
    let quote = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::BlockQuote(spans) => Some(spans_text(spans)),
            _ => None,
        })
        .expect("multiline raw HTML blockquote");
    assert!(quote.contains("quote line"));
    let video = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::VideoCard(c) => Some(c),
            _ => None,
        })
        .expect("multiline raw HTML video card");
    assert!(video.poster.is_some());
    assert_eq!(video.link.as_deref(), Some("https://example.org/v"));
    assert!(video.prefix.contains("视频未嵌入 PDF"));
    let paras = paragraph_texts(&native.blocks);
    assert!(paras.iter().any(|p| p.contains("开头段落")));
    assert!(paras.iter().any(|p| p.contains("结尾段落")));
    assert!(!format!("{:?}", native.blocks).contains("MissingImage"));
}

#[test]
fn cross_event_raw_inline_wrappers_keep_styles_links_and_paragraph_boundaries() {
    let body = "文字前 <a href=\"https://example.org/y\"><img src=\"files/inline/hero.jpg\" alt=\"内联链接图\"></a> 文字后\n\n链接 <a href=\"https://example.org/z\">文本链接</a> 结束\n\n粗体前 <strong>粗体词</strong> <span class=\"img-missing\">灰字</span> 末尾\n\n素材 <a href=\"https://example.org/i\">![链接图注](files/inline/forest.jpg)</a> 尾\n\n<p>para one <img src=\"files/inline/hero.jpg\" alt=\"p1图\"> end one</p>\n<p>para two <img src=\"files/inline/hero.jpg\" alt=\"p2图\"> end two</p>\n";
    let mut images = HashMap::new();
    images.insert(
        "files/inline/hero.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,SEVSTw==".to_string(),
            width: 1818,
            height: 1213,
        },
    );
    images.insert(
        "files/inline/forest.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,Rk9SRVNU".to_string(),
            width: 463,
            height: 720,
        },
    );
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &images);
    let figures: Vec<&super::native_doc::FigureBlock> = native
        .blocks
        .iter()
        .filter_map(|b| match b {
            NativeBlock::Figure(f) => Some(f),
            _ => None,
        })
        .collect();
    assert!(figures
        .iter()
        .any(|f| f.alt == "内联链接图" && f.link.as_deref() == Some("https://example.org/y")));
    assert!(figures
        .iter()
        .any(|f| f.alt == "链接图注" && f.link.as_deref() == Some("https://example.org/i")));
    assert!(figures.iter().any(|f| f.alt == "p1图"));
    assert!(figures.iter().any(|f| f.alt == "p2图"));
    let all_spans: Vec<&InlineSpan> = native
        .blocks
        .iter()
        .filter_map(|b| match b {
            NativeBlock::Paragraph(spans) => Some(spans.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(all_spans
        .iter()
        .any(|s| s.text.contains("文本链接") && s.link.as_deref() == Some("https://example.org/z")));
    assert!(all_spans.iter().any(|s| s.text.contains("粗体词") && s.bold));
    assert!(all_spans.iter().any(|s| s.text.contains("灰字") && s.muted));
    let paras = paragraph_texts(&native.blocks);
    assert!(paras.iter().any(|p| p.contains("para one")));
    assert!(paras.iter().any(|p| p.trim() == "end one"));
    assert!(paras.iter().any(|p| p.contains("para two")));
    assert!(paras.iter().any(|p| p.trim() == "end two"));
    assert!(!paras.iter().any(|p| p.contains("end one") && p.contains("para two")));
    let pos = |needle: &str| {
        native.blocks.iter().position(|b| match b {
            NativeBlock::Paragraph(spans) => spans_text(spans).contains(needle),
            NativeBlock::Figure(f) => f.alt == needle,
            _ => false,
        })
    };
    assert!(pos("para one") < pos("p1图"));
    assert!(pos("p1图") < pos("end one"));
    assert!(pos("end one") < pos("para two"));
    assert!(pos("para two") < pos("p2图"));
    assert!(pos("p2图") < pos("end two"));
}

#[test]
fn list_items_preserve_all_block_children_in_order_for_markdown_and_html() {
    let body = "- item before\n\n  ```rust\n  code line\n  ```\n\n  after code\n\n  > quote inside\n\n  ## heading inside\n\n  <table>\n  <tr><th>TH</th></tr>\n  <tr><td>TD</td></tr>\n  </table>\n\n  <video data-ff-id=\"v0\"></video>\n\n  <hr>\n\n- item two\n";
    let mut videos = HashMap::new();
    videos.insert(
        "v0".to_string(),
        PdfVideoAsset {
            link: "https://example.org/v0".to_string(),
            poster_key: None,
        },
    );
    let doc = sample_doc(body, &[], false, &videos);
    let native = build_native_document(&doc, &HashMap::new());
    let list = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("markdown list");
    assert_eq!(list.items.len(), 2);
    let dump = format!("{:?}", list.items[0].blocks);
    for needle in [
        "item before",
        "CodeBlock",
        "code line",
        "after code",
        "BlockQuote",
        "quote inside",
        "Heading",
        "heading inside",
        "Table",
        "TD",
        "VideoCard",
        "https://example.org/v0",
        "HorizontalRule",
    ] {
        assert!(dump.contains(needle), "missing {needle} in {dump}");
    }
    let idx = |needle: &str| dump.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
    assert!(idx("item before") < idx("CodeBlock"));
    assert!(idx("CodeBlock") < idx("after code"));
    assert!(idx("after code") < idx("BlockQuote"));
    assert!(idx("BlockQuote") < idx("heading inside"));
    assert!(idx("heading inside") < idx("Table"));
    assert!(idx("Table") < idx("VideoCard"));
    assert!(idx("VideoCard") < idx("HorizontalRule"));
    assert_eq!(item_paragraph_texts(&list.items[1]), vec!["item two"]);

    let raw_body = "<ul>\n<li>li-before\n<table>\n<tr><td>TD</td></tr>\n</table>\n</li>\n<li><video data-ff-id=\"v0\"></video></li>\n<li>after<hr></li>\n<li><blockquote><p>q</p></blockquote></li>\n<li><h3>raw heading</h3></li>\n<li><pre>pre text</pre></li>\n</ul>\n";
    let raw_doc = sample_doc(raw_body, &[], false, &videos);
    let raw_native = build_native_document(&raw_doc, &HashMap::new());
    let raw_list = raw_native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("raw html list with blocks");
    assert_eq!(raw_list.items.len(), 6, "video-only item must not vanish");
    let raw_dump = format!("{:?}", raw_list);
    for needle in [
        "li-before",
        "Table",
        "TD",
        "VideoCard",
        "https://example.org/v0",
        "after",
        "HorizontalRule",
        "BlockQuote",
        "raw heading",
        "pre text",
        "CodeBlock",
    ] {
        assert!(raw_dump.contains(needle), "missing {needle} in {raw_dump}");
    }
}

#[test]
fn inline_raw_html_script_and_style_are_skipped_without_losing_neighbors() {
    let body = "前文<script>window.bad = 1</script>后文 <style>.x{color:red}</style>结尾";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let all = paragraph_texts(&native.blocks).join("");
    assert!(all.contains("前文"), "all={all}");
    assert!(all.contains("后文"), "all={all}");
    assert!(all.contains("结尾"), "all={all}");
    assert!(!all.contains("window.bad"), "all={all}");
    assert!(!all.contains("color:red"), "all={all}");
}

fn body_blocks(native: &super::native_doc::NativeDocument) -> Vec<&NativeBlock> {
    native
        .blocks
        .iter()
        .filter(|b| {
            !matches!(
                b,
                NativeBlock::Eyebrow(_)
                    | NativeBlock::Title(_)
                    | NativeBlock::Meta(_)
                    | NativeBlock::Note(_)
            )
        })
        .collect()
}

fn quote_text(block: &NativeBlock) -> Option<String> {
    match block {
        NativeBlock::BlockQuote(spans) => Some(spans_text(spans)),
        _ => None,
    }
}

#[test]
fn markdown_blockquote_lists_keep_list_structure_and_order() {
    let doc = sample_doc("> - a\n> - b\n", &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let blocks = body_blocks(&native);
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    let NativeBlock::List(list) = blocks[0] else {
        panic!("expected list, got {:?}", blocks[0]);
    };
    assert!(!list.ordered);
    assert_eq!(list.items.len(), 2);
    assert!(item_paragraph_texts(&list.items[0])
        .iter()
        .any(|t| t.trim() == "a"));
    assert!(item_paragraph_texts(&list.items[1])
        .iter()
        .any(|t| t.trim() == "b"));
    assert!(quote_text(&blocks[0]).is_none());

    let doc = sample_doc(
        "> intro para\n>\n> - a\n> - b\n>\n> after\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let blocks = body_blocks(&native);
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    assert!(quote_text(blocks[0])
        .as_deref()
        .is_some_and(|t| t.trim() == "intro para"));
    let NativeBlock::List(list) = blocks[1] else {
        panic!("expected list middle, got {:?}", blocks[1]);
    };
    assert_eq!(list.items.len(), 2);
    assert!(item_paragraph_texts(&list.items[0])
        .iter()
        .any(|t| t.trim() == "a"));
    assert!(item_paragraph_texts(&list.items[1])
        .iter()
        .any(|t| t.trim() == "b"));
    assert!(quote_text(blocks[2])
        .as_deref()
        .is_some_and(|t| t.trim() == "after"));
    let dump = format!("{:?}", native.blocks);
    assert!(!dump.contains("abafter"), "{dump}");
    assert!(!dump.contains("\"ab\""), "{dump}");

    let doc = sample_doc("> outer\n>\n> > inner\n>\n> tail\n", &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let quotes: Vec<String> = body_blocks(&native)
        .iter()
        .filter_map(|b| quote_text(b))
        .map(|t| t.trim().to_string())
        .collect();
    assert_eq!(quotes, vec!["outer", "inner", "tail"]);

    let doc = sample_doc(
        "> - item a\n>\n>   ```\n>   code\n>   ```\n>\n> - item b\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let blocks = body_blocks(&native);
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    let NativeBlock::List(list) = blocks[0] else {
        panic!("expected list, got {:?}", blocks[0]);
    };
    assert_eq!(list.items.len(), 2);
    let first = format!("{:?}", list.items[0].blocks);
    assert!(first.contains("item a"), "{first}");
    assert!(first.contains("CodeBlock"), "{first}");
    assert!(first.contains("code"), "{first}");
    assert!(item_paragraph_texts(&list.items[1])
        .iter()
        .any(|t| t.trim() == "item b"));
    assert!(!format!("{:?}", list.items).contains("item acode"));

    let doc = sample_doc(
        "> quote before\n>\n> ```\n> code\n> ```\n>\n> | A | B |\n> |---|---|\n> | 1 | 2 |\n>\n> quote after\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let blocks = body_blocks(&native);
    let dump = format!("{:?}", blocks);
    assert!(blocks.len() >= 4, "{dump}");
    assert_eq!(quote_text(blocks[0]).as_deref().map(str::trim), Some("quote before"));
    assert!(matches!(blocks[1], NativeBlock::CodeBlock { text, .. } if text.contains("code")));
    assert!(matches!(blocks[2], NativeBlock::Table(_)));
    assert_eq!(quote_text(blocks[3]).as_deref().map(str::trim), Some("quote after"));
    assert!(!dump.contains("quotebefore"));
}

#[test]
fn unclosed_inline_raw_html_does_not_swallow_following_markdown() {
    for (label, body, marker, list_marker) in [
        (
            "script",
            "前文 <script>var bad=1;\n\n后文段落 markdown 内容\n\n- list after script\n",
            "bad=1",
            "list after script",
        ),
        (
            "style",
            "前文 <style>.x{color:red}\n\n后文段落 markdown 内容\n\n- list after style\n",
            "color:red",
            "list after style",
        ),
        (
            "video",
            "前文 <video src=\"https://example.org/v.mp4\">fallback text\n\n后文段落\n\n- list after video\n",
            "fallback text",
            "list after video",
        ),
        (
            "audio",
            "前文 <audio src=\"https://example.org/a.mp3\">fallback audio\n\n后文段落\n\n- list after audio\n",
            "fallback audio",
            "list after audio",
        ),
        (
            "iframe",
            "前文 <iframe src=\"https://example.org/e\">fallback frame\n\n后文段落\n\n- list after frame\n",
            "fallback frame",
            "list after frame",
        ),
    ] {
        let doc = sample_doc(body, &[], false, empty_videos());
        let native = build_native_document(&doc, &HashMap::new());
        let all = format!("{:?}", native.blocks);
        assert!(all.contains("前文"), "{label} missing prefix: {all}");
        assert!(all.contains("后文段落"), "{label} swallowed paragraph: {all}");
        assert!(all.contains(list_marker), "{label} swallowed list: {all}");
        assert!(!all.contains(marker), "{label} leaked suppressed content: {all}");
        assert!(
            native.blocks.iter().any(|b| matches!(b, NativeBlock::List(_))),
            "{label} list missing: {all}"
        );
    }
}

#[test]
fn unclosed_raw_html_block_script_and_video_do_not_swallow_following_paragraphs() {
    let doc = sample_doc(
        "前序段落\n\n<script>\nvar bad = 1;\n\n正常段落 two\n\n- list after raw script\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(all.contains("前序段落"), "prefix before script lost: {all}");
    assert!(!all.contains("var bad"), "script block leaked: {all}");
    assert!(!all.contains("正常段落 two"), "unclosed script block must mask to EOF: {all}");
    assert!(
        !native.blocks.iter().any(|b| matches!(b, NativeBlock::List(_))),
        "unclosed script block must not recover later list: {all}"
    );

    let mut videos = HashMap::new();
    videos.insert(
        "v0".to_string(),
        PdfVideoAsset {
            link: "https://example.org/v0".to_string(),
            poster_key: None,
        },
    );
    let doc = sample_doc(
        "<video data-ff-id=\"v0\">\ninner fallback\n\n正常段落\n",
        &[],
        false,
        &videos,
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(all.contains("正常段落"), "video block swallowed: {all}");
    assert!(!all.contains("inner fallback"), "video block leaked fallback: {all}");

    let doc = sample_doc("<script>\nalert(1)\n</script>\n\n正常段落\n", &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(all.contains("正常段落"), "closed script lost next paragraph: {all}");
    assert!(!all.contains("alert(1)"), "closed script leaked body: {all}");

    let doc = sample_doc(
        "<video data-ff-id=\"v0\"></video>\n\n正常段落\n",
        &[],
        false,
        &videos,
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(all.contains("正常段落"), "closed video lost next paragraph: {all}");
    assert!(all.contains("VideoCard"), "closed video missing card: {all}");
}

#[test]
fn raw_inline_quoted_attribute_and_unclosed_boundaries_in_list_and_heading() {
    let doc = sample_doc(
        "前 <span title=\"a > b\">内文</span> 后\n\n下一段\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    for needle in ["前", "内文", "后", "下一段"] {
        assert!(all.contains(needle), "missing {needle} in {all}");
    }
    assert!(!all.contains("b\">"), "attribute > split leaked: {all}");

    let doc = sample_doc(
        "- 前项 <script>bad\n- 后项\n\n## 标题 <style>.x{color:red}\n\n尾部段落\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    for needle in ["前项", "后项", "标题", "尾部段落"] {
        assert!(all.contains(needle), "missing {needle} in {all}");
    }
    assert!(!all.contains("bad"), "unclosed script leaked: {all}");
    assert!(!all.contains("color:red"), "unclosed style leaked: {all}");
    let list = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("list preserved after unclosed inline script");
    assert_eq!(list.items.len(), 2);
    assert!(native
        .blocks
        .iter()
        .any(|b| matches!(b, NativeBlock::Heading { text, .. } if text.contains("标题"))));
}

#[test]
fn closed_inline_raw_html_across_blank_lines_keeps_close_semantics() {
    for (label, body, forbidden) in [
        (
            "script",
            "前文 <script>\nvar a=1;\n\nvar b=2;\n</script> 后文\n\n正常段落\n",
            &["var a", "var b"][..],
        ),
        (
            "script-multiblank",
            "前文 <script>\nvar a=1;\n\nvar b=2;\n\nvar c=3;\n</script> 后文\n\n正常段落\n",
            &["var a", "var b", "var c"][..],
        ),
        (
            "style",
            "前文 <style>\n.a{}\n\n.b{}\n</style> 后文\n\n正常段落\n",
            &[".a{}", ".b{}"][..],
        ),
    ] {
        let doc = sample_doc(body, &[], false, empty_videos());
        let native = build_native_document(&doc, &HashMap::new());
        let all = format!("{:?}", native.blocks);
        for bad in forbidden {
            assert!(!all.contains(bad), "{label} leaked {bad}: {all}");
        }
        for needle in ["前文", "后文", "正常段落"] {
            assert!(all.contains(needle), "{label} missing {needle}: {all}");
        }
    }

    let doc = sample_doc(
        "前文 <script>\nvar a=1;\n\nvar b=2;\n</script> 后文\n\n- list after\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains("var a") && !all.contains("var b"), "{all}");
    let list = native
        .blocks
        .iter()
        .find_map(|b| match b {
            NativeBlock::List(l) => Some(l),
            _ => None,
        })
        .expect("list after closed script lost");
    assert_eq!(list.items.len(), 1);
    assert!(item_paragraph_texts(&list.items[0])
        .iter()
        .any(|t| t.trim() == "list after"));

    let mut videos = HashMap::new();
    videos.insert(
        "v0".to_string(),
        PdfVideoAsset {
            link: "https://example.org/v0".to_string(),
            poster_key: None,
        },
    );
    let doc = sample_doc(
        "前文 <video data-ff-id=\"v0\">\nfallback inner\n\n</video> 后文\n\n正常段落\n",
        &[],
        false,
        &videos,
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(all.contains("VideoCard"), "closed video across blank lost card: {all}");
    assert!(!all.contains("fallback inner"), "closed video leaked fallback: {all}");
    for needle in ["前文", "后文", "正常段落"] {
        assert!(all.contains(needle), "video missing {needle}: {all}");
    }

    let doc = sample_doc(
        "前文 <audio src=\"https://example.org/a.mp3\">\nfallback audio\n\n</audio> 后文\n\n正常段落\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains("fallback audio"), "closed audio leaked fallback: {all}");
    assert!(all.contains("嵌入内容未包含在 PDF 中"), "closed audio placeholder lost: {all}");
    for needle in ["前文", "后文", "正常段落"] {
        assert!(all.contains(needle), "audio missing {needle}: {all}");
    }

    let doc = sample_doc(
        "前文 <iframe src=\"https://example.org/frame\">\nfallback frame\n\n</iframe> 后文\n\n正常段落\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(all.contains("VideoCard"), "closed iframe across blank lost card: {all}");
    assert!(!all.contains("fallback frame"), "closed iframe leaked fallback: {all}");
    for needle in ["前文", "后文", "正常段落"] {
        assert!(all.contains(needle), "iframe missing {needle}: {all}");
    }
}

#[test]
fn unclosed_raw_block_script_style_comment_masks_whole_block() {
    for (label, body, forbidden) in [
        (
            "script",
            "前序段落\n\n<script>\nvar a=1;\n\nvar b=2;\n\n正常段落\n",
            ["var a", "var b", "正常段落"],
        ),
        (
            "style",
            "前序段落\n\n<style>\n.a{}\n\n.b{}\n\n正常段落\n",
            [".a{}", ".b{}", "正常段落"],
        ),
        (
            "comment",
            "前序段落\n\n<!--\ncomment one\n\ncomment two\n\n正常段落\n",
            ["comment one", "comment two", "正常段落"],
        ),
    ] {
        let doc = sample_doc(body, &[], false, empty_videos());
        let native = build_native_document(&doc, &HashMap::new());
        let all = format!("{:?}", native.blocks);
        assert!(all.contains("前序段落"), "{label} lost prefix: {all}");
        for bad in forbidden {
            assert!(!all.contains(bad), "{label} leaked {bad}: {all}");
        }
    }
}

#[test]
fn closed_raw_block_text_html_with_blank_lines_skips_body_and_keeps_following() {
    for (label, body, forbidden) in [
        (
            "script",
            "<script>\nvar a=1;\n\nvar b=2;\n</script>\n\n正常段落\n",
            ["var a", "var b"],
        ),
        (
            "style",
            "<style>\n.a{}\n\n.b{}\n</style>\n\n正常段落\n",
            [".a{}", ".b{}"],
        ),
        (
            "comment",
            "<!--\ncomment one\n\ncomment two\n-->\n\n正常段落\n",
            ["comment one", "comment two"],
        ),
    ] {
        let doc = sample_doc(body, &[], false, empty_videos());
        let native = build_native_document(&doc, &HashMap::new());
        let all = format!("{:?}", native.blocks);
        for bad in forbidden {
            assert!(!all.contains(bad), "{label} leaked {bad}: {all}");
        }
        assert!(all.contains("正常段落"), "{label} lost following paragraph: {all}");
    }
}

#[test]
fn unclosed_raw_block_text_html_inside_blockquote_preserves_quote_tail_and_outside() {
    for (label, body, forbidden) in [
        (
            "style",
            "> <style>.x{}\n>\n> quote after\n\noutside\n",
            [".x{}"],
        ),
        (
            "script",
            "> <script>var bad=1;\n>\n> quote after\n\noutside\n",
            ["var bad"],
        ),
        (
            "comment",
            "> <!-- hidden comment\n>\n> quote after\n\noutside\n",
            ["hidden comment"],
        ),
    ] {
        let doc = sample_doc(body, &[], false, empty_videos());
        let native = build_native_document(&doc, &HashMap::new());
        let all = format!("{:?}", native.blocks);
        for bad in forbidden {
            assert!(!all.contains(bad), "{label} leaked {bad}: {all}");
        }
        assert!(all.contains("quote after"), "{label} lost quote tail: {all}");
        assert!(all.contains("outside"), "{label} lost outside paragraph: {all}");
    }

    let doc = sample_doc(
        "> <style>.x{}\n>\n> more style\n> </style>\n>\n> quote after\n\noutside\n",
        &[],
        false,
        empty_videos(),
    );
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains(".x{}") && !all.contains("more style"), "{all}");
    assert!(all.contains("quote after"), "{all}");
    assert!(all.contains("outside"), "{all}");
}

fn trimmed_paragraphs(native: &super::native_doc::NativeDocument) -> Vec<String> {
    paragraph_texts(&native.blocks)
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[test]
fn unclosed_inline_raw_html_does_not_pair_with_later_closed_instance() {
    let body = "前文 <script>bad\n\n正常段落\n\n中间 <script>c\n\nd\n</script> 后文\n\n尾段\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let paras = trimmed_paragraphs(&native);
    assert_eq!(paras, vec!["前文", "正常段落", "中间", "后文", "尾段"], "{paras:?}");
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains("bad") && !all.contains("\"c\"") && !all.contains("\"d\""), "{all}");

    let body = "前文 <style>bad\n\n正常段落\n\n中间 <style>ok\n\nx\n</style> 后文\n\n尾段\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let paras = trimmed_paragraphs(&native);
    assert_eq!(paras, vec!["前文", "正常段落", "中间", "后文", "尾段"], "{paras:?}");
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains("bad") && !all.contains("ok") && !all.contains("\"x\""), "{all}");

    let body = "前文 <script>bad\n\n正常段落\n\n中间 <script>ok</script> 后文\n\n尾段\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let paras = trimmed_paragraphs(&native);
    assert_eq!(paras, vec!["前文", "正常段落", "中间  后文", "尾段"], "{paras:?}");
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains("bad") && !all.contains("ok"), "{all}");

    let mut videos = HashMap::new();
    videos.insert(
        "v0".to_string(),
        PdfVideoAsset {
            link: "https://example.org/v0".to_string(),
            poster_key: None,
        },
    );
    let body = "前文 <video data-ff-id=\"v0\">bad\n\n正常段落\n\n中间 <video data-ff-id=\"v0\"></video> 后文\n\n尾段\n";
    let doc = sample_doc(body, &[], false, &videos);
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert_eq!(native.blocks.iter().filter(|b| matches!(b, NativeBlock::VideoCard(_))).count(), 1, "{all}");
    assert!(!all.contains("bad"), "{all}");
    for needle in ["前文", "正常段落", "中间", "后文", "尾段"] {
        assert!(all.contains(needle), "missing {needle}: {all}");
    }

    let body = "前文 <iframe src=\"https://example.org/f\">bad\n\n正常段落\n\n中间 <iframe src=\"https://example.org/f\"></iframe> 后文\n\n尾段\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert_eq!(native.blocks.iter().filter(|b| matches!(b, NativeBlock::VideoCard(_))).count(), 1, "{all}");
    assert!(!all.contains("bad"), "{all}");
    for needle in ["前文", "正常段落", "中间", "后文", "尾段"] {
        assert!(all.contains(needle), "missing {needle}: {all}");
    }

    let body = "前文 <audio src=\"https://example.org/a.mp3\">bad\n\n正常段落\n\n中间 <audio src=\"https://example.org/a.mp3\"></audio> 后文\n\n尾段\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let all = format!("{:?}", native.blocks);
    assert_eq!(all.matches("嵌入内容未包含在 PDF 中").count(), 1, "{all}");
    assert!(!all.contains("bad"), "{all}");
    for needle in ["前文", "正常段落", "中间", "后文", "尾段"] {
        assert!(all.contains(needle), "missing {needle}: {all}");
    }

    let body = "前文 <script>bad\n\n正常段落\n\n<script>\nok\n</script>\n\n尾段\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let paras = trimmed_paragraphs(&native);
    assert_eq!(paras, vec!["前文", "正常段落", "尾段"], "{paras:?}");
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains("bad") && !all.contains("\"ok\""), "{all}");
}

#[test]
fn closed_inline_script_with_close_in_multichunk_html_block_suppresses_body() {
    let body = "前文 <script>bad\n\n</div>\ntext\n</script> after\n\n尾段\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let paras = trimmed_paragraphs(&native);
    assert_eq!(paras, vec!["前文", "after", "尾段"], "{paras:?}");
    let all = format!("{:?}", native.blocks);
    assert!(!all.contains("bad"), "{all}");
}

#[test]
fn closed_inline_raw_html_across_blanks_preserves_paragraph_list_and_quote_structure() {
    for body in [
        "前文 <script>\nvar a=1;\n\nvar b=2;\n</script>\n后文段\n\n正常段落\n",
        "前文 <style>\n.a{}\n\n.b{}\n</style>\n后文段\n\n正常段落\n",
        "前文 <script>\nvar a=1;\n\n---\n\n```\nfake code\n```\n\nvar b=2;\n</script>\n后文段\n\n正常段落\n",
    ] {
        let doc = sample_doc(body, &[], false, empty_videos());
        let native = build_native_document(&doc, &HashMap::new());
        assert_eq!(
            trimmed_paragraphs(&native),
            vec!["前文", "后文段", "正常段落"],
            "body={body}"
        );
        assert!(
            !native.blocks.iter().any(|b| matches!(
                b,
                NativeBlock::HorizontalRule | NativeBlock::CodeBlock { .. }
            )),
            "fake script body block leaked: {:?}",
            native.blocks
        );
    }

    let body = "- item one <script>\na\n\nb\n</script> after\n\noutside paragraph\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let lists: Vec<&ListBlock> = native.blocks.iter().filter_map(|b| match b {
        NativeBlock::List(l) => Some(l),
        _ => None,
    }).collect();
    assert_eq!(lists.len(), 1, "{nativ:?}", nativ = native.blocks);
    assert_eq!(lists[0].items.len(), 1);
    assert_eq!(item_paragraph_texts(&lists[0].items[0]).iter().map(|s| s.trim().to_string()).collect::<Vec<_>>(), vec!["item one"]);
    assert!(lists[0].items[0].blocks.iter().all(|b| !matches!(b, ListItemBlock::List(_))), "{:?}", lists[0].items[0].blocks);
    assert_eq!(trimmed_paragraphs(&native), vec!["after", "outside paragraph"]);

    let body = "- item one <script>\na\n\nb\n</script> after\n- item two\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let lists: Vec<&ListBlock> = native.blocks.iter().filter_map(|b| match b {
        NativeBlock::List(l) => Some(l),
        _ => None,
    }).collect();
    assert_eq!(lists.len(), 2, "{nativ:?}", nativ = native.blocks);
    assert_eq!(lists[0].items.len(), 1);
    assert_eq!(lists[1].items.len(), 1);
    assert_eq!(item_paragraph_texts(&lists[1].items[0]).iter().map(|s| s.trim().to_string()).collect::<Vec<_>>(), vec!["item two"]);
    assert!(lists[0].items[0].blocks.iter().all(|b| !matches!(b, ListItemBlock::List(_))), "{:?}", lists[0].items[0].blocks);

    let body = "> - item one <script>\n> a\n>\n> b\n> </script> after\n> - item two\n\noutside\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let lists: Vec<&ListBlock> = native.blocks.iter().filter_map(|b| match b {
        NativeBlock::List(l) => Some(l),
        _ => None,
    }).collect();
    assert_eq!(lists.len(), 2, "{nativ:?}", nativ = native.blocks);
    assert!(lists.iter().all(|l| l.items.len() == 1));
    assert!(lists.iter().all(|l| l.items[0].blocks.iter().all(|b| !matches!(b, ListItemBlock::List(_)))));
    assert_eq!(trimmed_paragraphs(&native), vec!["outside"]);
    let quotes: Vec<String> = native.blocks.iter().filter_map(quote_text).collect();
    assert!(quotes.iter().any(|q| q.trim() == "after"), "{quotes:?}");

    let mut videos = HashMap::new();
    videos.insert(
        "v0".to_string(),
        PdfVideoAsset {
            link: "https://example.org/v0".to_string(),
            poster_key: None,
        },
    );
    let body = "- item one <video data-ff-id=\"v0\">\nfallback\n\n</video> after\n- item two\n";
    let doc = sample_doc(body, &[], false, &videos);
    let native = build_native_document(&doc, &HashMap::new());
    let lists: Vec<&ListBlock> = native.blocks.iter().filter_map(|b| match b {
        NativeBlock::List(l) => Some(l),
        _ => None,
    }).collect();
    assert_eq!(lists.len(), 2, "{nativ:?}", nativ = native.blocks);
    assert!(lists.iter().all(|l| l.items.len() == 1));
    assert!(lists.iter().all(|l| l.items[0].blocks.iter().all(|b| !matches!(b, ListItemBlock::List(_)))));
    assert!(native.blocks.iter().any(|b| matches!(b, NativeBlock::VideoCard(_))));
    assert!(!format!("{:?}", native.blocks).contains("fallback"));

    let body = "> quote <script>\n> a\n>\n> b\n> </script> after\n\noutside\n";
    let doc = sample_doc(body, &[], false, empty_videos());
    let native = build_native_document(&doc, &HashMap::new());
    let quotes: Vec<String> = native.blocks.iter().filter_map(quote_text).map(|t| t.trim().to_string()).collect();
    assert_eq!(quotes, vec!["quote", "after"], "{nativ:?}", nativ = native.blocks);
    assert_eq!(trimmed_paragraphs(&native), vec!["outside"]);
}

#[test]
fn top_margin_offset_applies_to_all_page_content() {
    assert!((CONTENT_TOP - MARGIN_TOP).abs() < 1e-9);
    assert!((CONTENT_BOTTOM - (MARGIN_TOP + CONTENT_H)).abs() < 1e-9);
    assert!((CONTENT_BOTTOM - (PAGE_H - MARGIN_BOTTOM)).abs() < 1e-6);

    // 首页眉题与续页首块均从内容区局部 0 起排，绘制后必须落到 MARGIN_TOP。
    let first_page_eyebrow_top = content_page_top(0.0);
    let continuation_first_block_top = content_page_top(0.0);
    assert!(first_page_eyebrow_top >= MARGIN_TOP - 1e-9);
    assert!((first_page_eyebrow_top - 62.36).abs() < 0.05);
    assert!(continuation_first_block_top >= MARGIN_TOP - 1e-9);
    assert!((continuation_first_block_top - first_page_eyebrow_top).abs() < 1e-9);

    // 内容最多占满 0..CONTENT_H，平移后底边不超过 MARGIN_TOP + CONTENT_H。
    let content_bottom = content_page_top(CONTENT_H);
    assert!((content_bottom - CONTENT_BOTTOM).abs() < 1e-6);
    assert!(content_bottom <= MARGIN_TOP + CONTENT_H + 1e-6);
    assert!(content_bottom <= PAGE_H - MARGIN_BOTTOM + 1e-6);

    // 链接注解矩形与正文共用同一 top 平移（如 302 图片链接 local top=32）。
    let local_link_top = 32.0;
    assert!((content_page_top(local_link_top) - (MARGIN_TOP + local_link_top)).abs() < 1e-9);

    // 页脚不参与内容平移，仍在页底 281-815 区间（基线距页底 30pt）。
    let footer_baseline_top = PAGE_H - FOOTER_BASELINE_Y;
    assert!((footer_baseline_top - 811.89).abs() < 0.05);
    assert!(footer_baseline_top > CONTENT_BOTTOM + 16.0);
}

#[test]
fn font_candidates_map_presets_to_installed_postscript_names() {
    use super::native_layout::BodyFontChoice;
    let cases = [
        (BodyFontChoice::Sans, "pingfang", "PingFangSC-Regular", "PingFangSC-Semibold"),
        (BodyFontChoice::Serif, "songti", "STSongti-SC-Regular", "STSongti-SC-Bold"),
        (BodyFontChoice::Kai, "kaiti", "STKaitiSC-Regular", "STKaitiSC-Bold"),
        (BodyFontChoice::Round, "yuanti", "STYuanti-SC-Regular", "STYuanti-SC-Bold"),
    ];
    for (choice, keyword, regular, bold) in cases {
        assert_eq!(body_font_family_keyword(choice), keyword);
        assert_eq!(body_postscript(choice, false, false), regular);
        assert_eq!(body_postscript(choice, true, false), bold);
        for (is_bold, expected) in [(false, regular), (true, bold)] {
            let candidates = body_postscript_candidates(choice, is_bold, false);
            assert_eq!(candidates[0], expected);
            assert!(candidates.len() >= 2, "{choice:?} 缺少同家族回退候选");
            for candidate in candidates {
                assert!(
                    font_name_matches_family(candidate, "", keyword),
                    "候选 {candidate} 不属于 {keyword}"
                );
            }
        }
        assert!(!font_name_matches_family("Helvetica", "Helvetica", keyword));
        assert!(!font_name_matches_family(
            "STSongti-SC-Regular",
            "Songti SC",
            keyword
        ) || choice == BodyFontChoice::Serif);
    }
    assert!(font_name_matches_family(
        "STSongti-SC-Regular",
        "Songti SC",
        "songti"
    ));
    assert!(font_name_matches_family("STKaitiSC-Regular", "Kaiti SC", "kaiti"));
    assert!(font_name_matches_family(
        "STYuanti-SC-Regular",
        "Yuanti SC",
        "yuanti"
    ));
    // 旧的不存在名称经 CTFontCreateWithName 会解析为 Helvetica，family 校验必须拒绝。
    assert!(!font_name_matches_family("Helvetica", "Helvetica", "songti"));
    assert!(!font_name_matches_family("Helvetica", "Helvetica", "kaiti"));
    assert!(!font_name_matches_family("Helvetica", "Helvetica", "yuanti"));

    for weight in [0u16, 500, 600] {
        let primary = ui_postscript(weight);
        assert!(primary.starts_with("PingFangSC-"));
        let candidates = ui_postscript_candidates(weight);
        assert_eq!(candidates[0], primary);
        assert!(candidates.iter().all(|c| font_name_matches_family(c, "", "pingfang")));
    }
    for bold in [false, true] {
        let primary = mono_postscript(bold);
        let candidates = mono_postscript_candidates(bold);
        assert_eq!(candidates[0], primary);
        assert!(candidates.iter().all(|c| font_name_matches_family(c, "", "menlo")));
    }
}


fn relative_luminance(rgb: Rgb) -> f64 {
    fn channel(v: u8) -> f64 {
        let c = v as f64 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(rgb.0) + 0.7152 * channel(rgb.1) + 0.0722 * channel(rgb.2)
}

fn contrast_on_white(rgb: Rgb) -> f64 {
    1.05 / (relative_luminance(rgb) + 0.05)
}

#[test]
fn print_palette_is_high_contrast_near_black_and_not_reader_gray_green() {
    // 主体文字统一近黑（正文/标题/列表/引用/表格/代码/汇总/批注/图注）：白底对比度 ≥ 15:1。
    for rgb in [
        PRINT_INK,
        PRINT_BODY,
        PRINT_TITLE,
        PRINT_CAPTION,
        PRINT_QUOTE,
        PRINT_CODE,
        PRINT_NOTE,
    ] {
        let ratio = contrast_on_white(rgb);
        assert!(ratio >= 15.0, "{rgb:?} contrast={ratio:.2}");
        assert!(rgb.0 <= 0x11 && rgb.1 <= 0x11 && rgb.2 <= 0x11, "{rgb:?} 不够黑");
    }
    // 辅助信息（页脚/meta/标签/缺失占位）为中性深灰，不得回到灰绿/浅灰。
    for rgb in [PRINT_MUTED, PRINT_FOOTER, PRINT_MISSING] {
        let ratio = contrast_on_white(rgb);
        assert!(ratio >= 7.0, "{rgb:?} contrast={ratio:.2}");
        assert!(rgb.0 == rgb.1 && rgb.1 == rgb.2, "{rgb:?} 应为中性深灰");
        assert!(rgb.0 <= 0x4a, "{rgb:?} 过浅");
    }
    // 链接保留深青强调但对比度仍须 ≥ 4.5:1，且与正文可区分。
    let link_ratio = contrast_on_white(PRINT_LINK);
    assert!(link_ratio >= 4.5, "link contrast={link_ratio:.2}");
    assert_ne!(PRINT_LINK, PRINT_BODY);
    // 浅底/边框保持克制，避免整页发灰（白底不变）。
    assert_eq!(PAPER_WHITE, Rgb(0xff, 0xff, 0xff));
    for bg in [NOTE_BG, CODE_BG, INLINE_CODE_BG, TABLE_HEAD_BG, VIDEO_BG] {
        assert!(bg.0 >= 0xe0 && bg.1 >= 0xe0 && bg.2 >= 0xe0, "{bg:?} 底纹过深");
    }
}
