//! 单篇 1MB Markdown 导入耗时；默认忽略：
//! `cargo test -p fullfold-core --release --test perf_article -- --ignored --nocapture`

use std::time::Instant;

use fullfold_core::{Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold};

#[test]
#[ignore = "1MB 文章性能基准，手动用 release 跑"]
fn perf_article_1mb() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();

    let mut markdown = String::from("# 大文章\n\n");
    while markdown.len() < 1_000_000 {
        markdown.push_str("这是用于性能测试的正文段落，包含中文与 English words。\n\n");
    }
    while !markdown.is_char_boundary(1_000_000.min(markdown.len())) {
        markdown.pop();
    }
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/big-article".to_string(),
            title: "1MB 文章".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown,
            html: "<html><body><p>1MB</p></body></html>".to_string(),
            text: String::new(),
            reading_min: 20,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };

    let started = Instant::now();
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let elapsed = started.elapsed();
    println!("ARTICLE_1MB_MS={:.2}", elapsed.as_secs_f64() * 1000.0);
    assert_eq!(report.accepted, 1);
    assert!(elapsed.as_secs_f64() < 5.0);
}
