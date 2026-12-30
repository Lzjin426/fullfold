use super::*;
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
fn base64_encodes_payload() {
    assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
    assert_eq!(base64_encode(b"PDF"), "UERG");
}
