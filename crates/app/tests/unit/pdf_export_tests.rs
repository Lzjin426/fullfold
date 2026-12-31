use super::*;
use super::palette::{
    CODE_BG, INLINE_CODE_BG, NOTE_BG, NOTE_BORDER, PAPER_WHITE, PRINT_BODY, PRINT_CAPTION,
    PRINT_CODE, PRINT_FOOTER, PRINT_INK, PRINT_LINK, PRINT_MISSING, PRINT_MUTED, PRINT_NOTE,
    PRINT_QUOTE, PRINT_TITLE, TABLE_BORDER, TABLE_HEAD_BG, VIDEO_BG,
};
use fullfold_core::Highlight;
use fullfold_core::highlight::HighlightStyle;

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

fn empty_video_assets() -> &'static HashMap<String, PdfVideoAsset> {
    static EMPTY: std::sync::LazyLock<HashMap<String, PdfVideoAsset>> =
        std::sync::LazyLock::new(HashMap::new);
    &EMPTY
}

fn sample_doc<'a>(body: &'a str, highlights: &'a [Highlight], include: bool) -> PdfDocument<'a> {
    PdfDocument {
        title: "把山路折进一张纸",
        author: Some("林遥"),
        published_at: Some("2026-10-18"),
        source_url: Some("https://field.example.org/shanxing"),
        body_markdown: body,
        note: "",
        highlights,
        include_highlights: include,
        font_family: Some("SimSun"),
        font_preset: "serif",
        cover_key: None,
        video_assets: empty_video_assets(),
    }
}

#[test]
fn title_cleanup_and_unique_paths_never_overwrite() {
    assert_eq!(pdf_title_stem("  A/B:C*D?E  "), "A B C D E");
    assert_eq!(pdf_title_stem("   "), crate::i18n::t("未命名剪藏"));
    let dir = tempfile::tempdir().expect("tempdir");
    let first = unique_pdf_path(dir.path(), "把山路折进一张纸");
    assert_eq!(
        first.file_name().and_then(|n| n.to_str()),
        Some("把山路折进一张纸.pdf")
    );
    std::fs::write(&first, b"%PDF-1").unwrap();
    let second = unique_pdf_path(dir.path(), "把山路折进一张纸");
    assert_eq!(
        second.file_name().and_then(|n| n.to_str()),
        Some("把山路折进一张纸 (2).pdf")
    );
    std::fs::write(&second, b"%PDF-1").unwrap();
    let third = unique_pdf_path(dir.path(), "把山路折进一张纸");
    assert_eq!(
        third.file_name().and_then(|n| n.to_str()),
        Some("把山路折进一张纸 (3).pdf")
    );
}

#[test]
fn publish_temp_rejects_invalid_pdf_and_keeps_existing_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bad = dir.path().join("bad.tmp");
    std::fs::write(&bad, b"not a pdf").unwrap();
    assert!(publish_pdf_temp(&bad, dir.path(), "文章").is_err());

    let good = dir.path().join("good.tmp");
    std::fs::write(&good, b"%PDF-1.7\nbody").unwrap();
    let existing = dir.path().join("文章.pdf");
    std::fs::write(&existing, b"%PDF-old").unwrap();
    let out = publish_pdf_temp(&good, dir.path(), "文章").expect("publish");
    assert_eq!(out.file_name().and_then(|n| n.to_str()), Some("文章 (2).pdf"));
    assert_eq!(std::fs::read(&existing).unwrap(), b"%PDF-old");
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF-"));
}

#[test]
fn source_domain_extracts_host_and_strips_www() {
    assert_eq!(
        source_domain("https://field.example.org/shanxing?x=1").as_deref(),
        Some("field.example.org")
    );
    assert_eq!(source_domain("https://www.example.com:8443/a").as_deref(), Some("example.com"));
    assert_eq!(source_domain("example.com/path").as_deref(), Some("example.com"));
    assert_eq!(source_domain(""), None);
}

#[test]
fn html_keeps_font_image_highlight_and_summary_switch() {
    let body = "# 把山路折进一张纸\n\n我把地图折小了一半。露在外面的只剩最近的一个弯。\n\n![图 01　山脊下的小路。](files/inline/hero.jpg)\n\n```rust\nlet x = 1 < 2;\n```\n";
    let start = body.find("我把地图折小了一半。").unwrap();
    let end = start + "我把地图折小了一半。".len();
    let highlights = vec![highlight(
        start,
        end,
        "我把地图折小了一半。",
        "yellow",
        "把下一段路折到最外面。",
    )];
    let mut images = HashMap::new();
    images.insert(
        "files/inline/hero.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,/9j/AA==".to_string(),
            width: 1600,
            height: 900,
        },
    );
    let on = render_a4_html(&sample_doc(body, &highlights, true), &images);
    assert!(on.contains("size: A4"));
    assert!(on.contains("field.example.org"));
    assert!(on.contains("counter(page)"));
    assert!(on.contains("SimSun"));
    assert!(on.contains("data:image/jpeg;base64,/9j/AA=="));
    assert!(on.contains("class=\"hl hl-yellow\""));
    assert!(on.contains("高亮与批注"));
    assert!(on.contains("把下一段路折到最外面。"));
    assert!(on.contains("let x = 1 &lt; 2;"));
    // 重复一级标题被遮掉，只在文档标题出现一次。
    assert_eq!(on.matches("把山路折进一张纸").count() >= 2, true);
    assert!(!on.contains("<h2>把山路折进一张纸</h2>"));

    let off = render_a4_html(&sample_doc(body, &highlights, false), &images);
    assert!(!off.contains("高亮与批注"));
    assert!(!off.contains("把下一段路折到最外面。"));
    assert!(!off.contains("class=\"hl hl-yellow\""));
    assert!(off.contains("我把地图折小了一半。"));
}

#[test]
fn portrait_image_uses_centered_sample_layout() {
    let mut images = HashMap::new();
    images.insert(
        "files/inline/forest.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,AAAA".to_string(),
            width: 463,
            height: 720,
        },
    );
    let body = "![图 02　走进林子。](files/inline/forest.jpg)\n";
    let html = render_a4_html(&sample_doc(body, &[], true), &images);
    assert!(html.contains("figure class=\"figure portrait\""));
    assert!(html.contains("img class=\"portrait\""));
    assert!(html.contains("max-height: 265pt"));
    assert!(html.contains("figure.portrait figcaption { text-align: center; }"));
}

#[test]
fn summary_uses_section_label_and_local_paragraph_count() {
    let body = "![图 01　山脊下的小路。](files/inline/hero.jpg)\n\n临出门，母亲在购物小票背面画了一张地图。\n\n山口的风把小票吹得哗哗响。\n\n我把地图折小了一半。\n\n![图 02　走进林子。](files/inline/forest.jpg)\n\n## 树根旁的记号\n\n进了林子，我在第一棵露出树根的杉树旁停下来。\n\n我画了一条斜线，又把它涂掉。回头看，那个弯才有了形状。\n";
    let q1 = "我把地图折小了一半。";
    let q2 = "回头看，那个弯才有了形状。";
    let start1 = body.find(q1).unwrap();
    let start2 = body.find(q2).unwrap();
    let highlights = vec![
        highlight(start1, start1 + q1.len(), q1, "yellow", "第一段批注"),
        highlight(start2, start2 + q2.len(), q2, "green", "第二段批注"),
    ];
    let html = render_a4_html(&sample_doc(body, &highlights, true), &HashMap::new());
    assert!(html.contains("<span class=\"hl-label\">文首</span>"));
    assert!(html.contains("<span class=\"hl-label\">树根旁的记号</span>"));
    assert!(html.contains("<div class=\"hl-meta\">第 3 段</div>"));
    assert!(html.contains("<div class=\"hl-meta\">第 2 段</div>"));
    assert!(!html.contains("摘录"));
    assert!(!html.contains("正文第"));
}

#[test]
fn video_blocks_degrade_to_poster_and_original_link() {
    let body = "正文前一段。\n\n<video data-ff-id=\"v0\" poster=\"files/videos/v0.jpg\"></video>\n\n正文后一段。\n\n<video data-ff-id=\"v1\"></video>\n\n<video poster=\"files/videos/v0.jpg\"><source src=\"https://cdn.example.org/clip.mp4\"></video>\n\n<iframe src=\"https://video.example.org/embed/42\"></iframe>\n\n<video src=\"https://cdn.example.org/plain.mp4\"></video>\n\n<audio src=\"https://example.org/a.mp3\"></audio>\n";
    let mut images = HashMap::new();
    images.insert(
        "files/videos/v0.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,VIDEO".to_string(),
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
    videos.insert(
        "v1".to_string(),
        PdfVideoAsset {
            link: "https://example.org/post/2".to_string(),
            poster_key: Some("files/videos/v0.jpg".to_string()),
        },
    );
    let mut doc = sample_doc(body, &[], true);
    doc.video_assets = &videos;
    let html = render_a4_html(&doc, &images);
    assert!(!html.contains("<video"));
    assert!(!html.contains("<iframe"));
    assert!(!html.contains("<audio"));
    assert_eq!(html.matches("class=\"video-card\"").count(), 5);
    assert!(html.contains("data:image/jpeg;base64,VIDEO"));
    assert!(html.contains("https://example.org/post/1"));
    assert!(html.contains("https://example.org/post/2"));
    assert!(html.contains("https://cdn.example.org/clip.mp4"));
    assert!(html.contains("https://video.example.org/embed/42"));
    assert!(html.contains("https://cdn.example.org/plain.mp4"));
    assert!(html.contains("视频未嵌入 PDF"));
    assert!(html.contains("嵌入内容未包含在 PDF 中"));
}

#[test]
fn unsupported_platform_gate_clears_dialog_exporting_and_reports_error() {
    use crate::state::pdf_export::gate_pdf_export_platform;

    let message = crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string();
    let mut exporting = true;
    let mut error = None;
    let result = gate_pdf_export_platform(false, &mut exporting, &mut error);
    assert_eq!(result, Err(message.clone()));
    assert!(!exporting, "提前拒绝时不能把弹窗留在导出中态");
    assert_eq!(error.as_deref(), Some(message.as_str()));

    // Win/Mac 已支持平台行为不变：不改导出态与既有错误。
    let mut exporting = false;
    let mut error = Some("已有错误".to_string());
    assert_eq!(gate_pdf_export_platform(true, &mut exporting, &mut error), Ok(()));
    assert!(!exporting);
    assert_eq!(error.as_deref(), Some("已有错误"));
}

#[test]
fn base64_encodes_payload() {
    assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
    assert_eq!(base64_encode(b"PDF"), "UERG");
}


fn palette_relative_luminance(rgb: super::palette::Rgb) -> f64 {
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

fn palette_contrast_on_white(rgb: super::palette::Rgb) -> f64 {
    1.05 / (palette_relative_luminance(rgb) + 0.05)
}

fn style_block(html: &str) -> &str {
    let start = html.find("<style>").expect("style open") + "<style>".len();
    let end = html[start..].find("</style>").expect("style close") + start;
    &html[start..end]
}

fn hex_colors_in(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 7 <= bytes.len() {
        if bytes[i] == b'#' {
            let candidate = &text[i..i + 7];
            if candidate[1..].chars().all(|c| c.is_ascii_hexdigit()) {
                out.push(candidate.to_ascii_lowercase());
                i += 7;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[test]
fn print_palette_css_is_single_source_high_contrast_and_theme_independent() {
    // 主体文字（正文/标题/各级标题/列表/引用/表格/代码/汇总/批注/图注）全部使用共享近黑。
    for ink in [
        PRINT_INK,
        PRINT_BODY,
        PRINT_TITLE,
        PRINT_CAPTION,
        PRINT_QUOTE,
        PRINT_CODE,
        PRINT_NOTE,
    ] {
        assert!(
            palette_contrast_on_white(ink) >= 15.0,
            "主体色 {ink:?} 对比度不足: {:.2}",
            palette_contrast_on_white(ink)
        );
    }
    for muted in [PRINT_MUTED, PRINT_FOOTER, PRINT_MISSING] {
        assert!(palette_contrast_on_white(muted) >= 7.0);
        assert!(muted.0 == muted.1 && muted.1 == muted.2, "次级必须是中性灰");
    }
    assert!(palette_contrast_on_white(PRINT_LINK) >= 4.5);

    let mut doc = sample_doc(
        "# 标题\n\n正文含[链接](https://example.org/x)与 `inline`。\n\n> 引用文字\n\n- 列表项\n\n```\ncode line\n```\n\n| 列甲 | 列乙 |\n| --- | --- |\n| 单元格 | 值 |\n\n![图 01　图片说明](files/inline/hero.jpg)\n",
        &[],
        true,
    );
    doc.note = "备注文字";
    let mut images = HashMap::new();
    images.insert(
        "files/inline/hero.jpg".to_string(),
        PdfImageAsset {
            data_url: "data:image/jpeg;base64,AAAA".to_string(),
            width: 1600,
            height: 900,
        },
    );
    let html = render_a4_html(&doc, &images);
    let css = style_block(&html);
    let lower_css = css.to_ascii_lowercase();

    // 旧阅读器灰绿/深灰文字色不得再进入打印 CSS/HTML。
    for old in [
        "#303938", "#222b29", "#586862", "#45524d", "#284741", "#4a5a55", "#2b6f63", "#7a8580",
    ] {
        assert!(!lower_css.contains(old), "旧灰绿色仍存在于 CSS: {old}");
    }
    assert!(!html.contains("__PRINT_"));
    assert!(!html.contains("__NOTE_"));
    assert!(!html.contains("__CODE_"));
    assert!(!html.contains("__INLINE_"));
    assert!(!html.contains("__TABLE_"));
    assert!(!html.contains("__VIDEO_"));
    assert!(!html.contains("__PAPER_"));
    assert!(!html.contains("__DOMAIN__"));
    assert!(!html.contains("__BODY_FONT__"));
    assert!(!html.contains("__HL_CLASSES__"));
    assert!(css.contains("color-scheme: light"));
    assert!(!css.contains("prefers-color-scheme"));
    assert!(!css.contains("var(--"));

    // 所有 CSS 颜色必须来自共享打印调色板（或既有高亮下划线派生色），不得另有私有定义。
    let mut allowed: Vec<String> = [
        PAPER_WHITE,
        PRINT_INK,
        PRINT_TITLE,
        PRINT_MUTED,
        PRINT_LINK,
        NOTE_BG,
        NOTE_BORDER,
        CODE_BG,
        INLINE_CODE_BG,
        TABLE_BORDER,
        TABLE_HEAD_BG,
        VIDEO_BG,
    ]
    .iter()
    .map(|c| c.css_hex().to_ascii_lowercase())
    .collect();
    for color in fullfold_core::highlight::HIGHLIGHT_COLORS {
        allowed.push(underline_hex(color.light_line).to_ascii_lowercase());
    }
    for token in hex_colors_in(css) {
        assert!(allowed.contains(&token), "CSS 出现未共享的打印颜色: {token}");
    }

    // 关键角色规则检查：标题标题用深近黑，正文/图注/引用/代码/汇总近黑，#404040 仅次级。
    let has_rule_color = |selector: &str, color: &str| {
        let start = css.find(selector).unwrap_or_else(|| panic!("missing selector {selector}"));
        let tail = &css[start..];
        let end = tail.find('}').unwrap_or(tail.len());
        tail[..end].to_ascii_lowercase().contains(color)
    };
    for selector in [
        "
body {",
        "
figcaption {",
        "
.video-card .video-caption {",
        "
.note-block {",
        "
blockquote {",
        "
pre {",
    ] {
        assert!(
            has_rule_color(selector, &PRINT_BODY.css_hex()),
            "{selector} 应使用打印正文近黑 {}",
            PRINT_BODY.css_hex()
        );
    }
    assert!(has_rule_color("
h1, h2, h3, h4 {", &PRINT_TITLE.css_hex()));
    assert!(has_rule_color("
h1.doc-title {", &PRINT_TITLE.css_hex()));
    assert!(has_rule_color("
.summary h1 {", &PRINT_TITLE.css_hex()));
    assert!(has_rule_color("
a {", &PRINT_LINK.css_hex()));
    assert!(has_rule_color("
.hl-note {", &PRINT_BODY.css_hex()));
    assert!(has_rule_color("
.hl-quote {", &PRINT_BODY.css_hex()));
    assert!(has_rule_color("
.hl-head {", &PRINT_BODY.css_hex()));
    assert!(has_rule_color("
.img-missing {", &PRINT_MISSING.css_hex()));
    assert!(has_rule_color("
.embed-placeholder", &PRINT_MISSING.css_hex()));
    assert!(has_rule_color("
.eyebrow {", &PRINT_MUTED.css_hex()));
    assert!(has_rule_color("
.meta {", &PRINT_MUTED.css_hex()));
    assert!(has_rule_color("
.hl-num", &PRINT_MUTED.css_hex()));
    assert!(has_rule_color("
.hl-meta {", &PRINT_MUTED.css_hex()));
    assert!(css.contains(&format!("color: {};", PRINT_FOOTER.css_hex())));
}
