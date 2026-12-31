use super::*;

#[::core::prelude::v1::test]
fn marker_roundtrip_handles_unicode_and_newlines() {
    let marker = translation_marker("b3", "译文第一行\n第二行 `code`");
    let parsed = parse_translation_comment(&marker).unwrap();
    assert_eq!(parsed.block_id, "b3");
    assert_eq!(parsed.text, "译文第一行\n第二行 `code`");
    assert!(!parsed.failed);
    assert!(marker.starts_with("<!--") && marker.ends_with("-->"));
    assert!(!marker.contains('\n'));
}

#[::core::prelude::v1::test]
fn marker_roundtrip_keeps_colon_unit_ids_for_lists_tables_quotes() {
    for id in ["b6:i0", "b1:r3:c2", "b4:q2"] {
        let marker = translation_marker(id, "单元格链接 **粗体**");
        let parsed = parse_translation_comment(&marker).expect("colon unit id marker");
        assert_eq!(parsed.block_id, id);
        assert_eq!(parsed.text, "单元格链接 **粗体**");
        assert!(!parsed.failed);
        let err = translation_error_marker(id);
        let parsed_err = parse_translation_comment(&err).expect("colon unit id error marker");
        assert_eq!(parsed_err.block_id, id);
        assert!(parsed_err.failed);
    }
}

#[::core::prelude::v1::test]
fn error_marker_parses() {
    let parsed = parse_translation_comment(&translation_error_marker("b7")).unwrap();
    assert!(parsed.failed);
    assert_eq!(parsed.block_id, "b7");
}

fn collect_text(items: &[TranslationInline], out: &mut String) {
    for item in items {
        match item {
            TranslationInline::Text(text) => out.push_str(text),
            TranslationInline::Code(_)
            | TranslationInline::Math(_)
            | TranslationInline::Image { .. } => {}
            TranslationInline::Strong(children)
            | TranslationInline::Emphasis(children)
            | TranslationInline::Strikethrough(children)
            | TranslationInline::Link { children, .. } => collect_text(children, out),
        }
    }
}

#[::core::prelude::v1::test]
fn translation_inline_renders_code_links_bold_and_italic_via_ast() {
    let source = "例如，函数 `render_blocks` 返回列表，而 [Markdown 规范](https://spec.commonmark.org/) 解释了 **规则** 与 *语法*。";
    let parsed = parse_translation_inline(source);
    let mut saw_code = false;
    let mut saw_link = false;
    let mut saw_strong = false;
    let mut saw_emphasis = false;
    for item in &parsed {
        match item {
            TranslationInline::Code(code) => {
                assert_eq!(code, "render_blocks");
                saw_code = true;
            }
            TranslationInline::Link { url, clickable, .. } => {
                assert!(clickable, "https link must stay clickable");
                assert_eq!(url, "https://spec.commonmark.org/");
                saw_link = true;
            }
            TranslationInline::Strong(children) => {
                let mut text = String::new();
                collect_text(children, &mut text);
                assert_eq!(text, "规则");
                saw_strong = true;
            }
            TranslationInline::Emphasis(children) => {
                let mut text = String::new();
                collect_text(children, &mut text);
                assert_eq!(text, "语法");
                saw_emphasis = true;
            }
            _ => {}
        }
    }
    assert!(saw_code && saw_link && saw_strong && saw_emphasis);
    let mut plain = String::new();
    collect_text(&parsed, &mut plain);
    assert!(!plain.contains('`'), "行内代码不应留字面反引号：{plain}");
    assert!(!plain.contains("]("), "链接不应留字面链接语法：{plain}");
    assert!(!plain.contains("**") && !plain.contains('*'), "强调语法不应裸露：{plain}");

    let rendered = sanitized_translation_markdown(source);
    assert!(rendered.contains('`') && rendered.contains("render_blocks"));
    assert!(rendered.contains("](https://spec.commonmark.org/)"));
    assert!(rendered.contains("**规则**") && rendered.contains("*语法*"));
    assert_eq!(
        parse_translation_inline(&rendered),
        parsed,
        "安全序列化后的 Markdown 重解析应还原同一行内结构：{rendered}"
    );
}

#[::core::prelude::v1::test]
fn translation_inline_non_http_links_and_raw_html_stay_plain_text() {
    for bad in [
        "javascript:alert(1)",
        "data:text/html,hi",
        "file:///tmp/a",
        "/relative/path",
        "ftp://example.com/x",
        "https://",
        "https://example.com/a b",
    ] {
        assert!(!is_http_url(bad), "非 http(s) 链接不可点击：{bad}");
    }
    for good in ["https://example.com", "http://example.com/a_(b)", "HTTPS://EXAMPLE.COM/"] {
        assert!(is_http_url(good), "http(s) 链接应可点击：{good}");
    }
    let source = "看 [恶意链接](javascript:alert(1)) 与 [相对链接](/docs) 以及 [规范](https://example.com/a_(b))。";
    let parsed = parse_translation_inline(source);
    let links: Vec<(&str, bool)> = parsed
        .iter()
        .filter_map(|item| match item {
            TranslationInline::Link { url, clickable, .. } => Some((url.as_str(), *clickable)),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        vec![
            ("javascript:alert(1)", false),
            ("/docs", true),
            ("https://example.com/a_(b)", true),
        ]
    );
    let rendered = sanitized_translation_markdown(source);
    assert!(!rendered.contains("javascript:"), "危险协议只保留可见文字：{rendered}");
    assert!(rendered.contains("](/docs)"), "相对链接保留可点击结构：{rendered}");
    assert!(rendered.contains("](<https://example.com/a_(b)>)"));

    let html_source = "正文 <script>alert(1)</script> 结束";
    let html_parsed = parse_translation_inline(html_source);
    assert!(html_parsed
        .iter()
        .all(|item| matches!(item, TranslationInline::Text(_))));
    let mut html_text = String::new();
    collect_text(&html_parsed, &mut html_text);
    assert_eq!(html_text, html_source);
    let html_rendered = sanitized_translation_markdown(html_source);
    assert!(!html_rendered.contains("<script>"), "原始 HTML 不得透传：{html_rendered}");
    assert!(!parse_translation_inline(&html_rendered)
        .iter()
        .any(|item| matches!(item, TranslationInline::Strong(_) | TranslationInline::Emphasis(_))));
}

#[::core::prelude::v1::test]
fn translation_retry_control_stops_mouse_down_before_click() {
    let source = include_str!("../../src/ui/reader/translation_blocks.rs").replace("\r\n", "\n");
    let start = source
        .find("fn render_retry_control(")
        .expect("retry control helper exists");
    let end = source[start..]
        .find("\n}\n")
        .map(|offset| start + offset)
        .expect("retry control helper ends");
    let body = &source[start..end];
    let mouse_down = body
        .find(".on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())")
        .expect("重试控件必须在 mouse_down 停止传播，避免被正文选择层吞掉");
    let click = body.find(".on_click(").expect("retry control has click handler");
    assert!(mouse_down < click, "stop_propagation 必须先于/挂在同一可点击控件上");
    assert!(body.contains(".occlude()"), "重试控件需要独立命中框");
    assert!(body.contains(".h(px(24.))"), "重试控件需要足够命中高度");
    assert!(body.contains("app.translation_retry_block(block_id, cx)"));
}
