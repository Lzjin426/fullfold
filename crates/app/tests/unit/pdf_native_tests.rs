use std::collections::HashMap;

use super::native_doc::{
    InlineSpan, NativeBlock, NativeDocument, build_native_document,
};
use super::native_layout::{
    BODY_LINE_H, BODY_SIZE, CAPTION_SIZE, CONTENT_H, CONTENT_W, CODE_SIZE, FOOTER_BASELINE_Y,
    FOOTER_SIZE, MARGIN_BOTTOM, MARGIN_SIDE, MARGIN_TOP, MAX_PAGES, META_SIZE, PAGE_H, PAGE_W,
    Rgb, TITLE_SIZE, TABLE_BORDER, TEXT, body_font_choice, body_postscript, check_page_limit,
    choose_video_link, decode_data_url, fit_image_within, footer_domain, footer_page_label,
    heading_metrics, mono_postscript, should_compact_sparse_tail, split_line_count, ui_postscript,
    underline_rgb,
};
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
    assert_eq!(TEXT, Rgb(0x30, 0x39, 0x38));
    assert_eq!(TABLE_BORDER, Rgb(0xd5, 0xdd, 0xd9));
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
    assert_eq!(body_postscript(super::native_layout::BodyFontChoice::Serif, false, false), "SongtiSC-Regular");
    assert_eq!(body_postscript(super::native_layout::BodyFontChoice::Serif, true, false), "SongtiSC-Bold");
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
