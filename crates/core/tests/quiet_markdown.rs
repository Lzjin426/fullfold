//! 面向 Quiet 的 Markdown 导出内容质量：10 类网页内容逐项锁定。

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold,
    Highlight, ImportSource, ItemKind, Patch, QuietMarkdownExport, Sort,
};

const RICH_MARKDOWN: &str = r#"# 富文本标题

## 行内与块级公式

中文公式$E=mc^2$紧邻汉字。

$$
a=1
b=2$$

$$
\begin{aligned}x&=1\\alpha y&=2\end{aligned}
$$

## 表格

| 命令 | 说明 |
| --- | --- |
| `a | b` | 管道 |
| `x ｜ y` | 全角 |

## 代码

    第一行 echo
    第二行 log

## HTML 残留

<details><summary>更多</summary>细节 &amp; 其他 &nbsp; 文本 E=mc<sup>2</sup></details>

-------

自动链接 <https://example.com/a_(b)>

引用式 [文字][ref]

[ref]: https://example.com/target

wiki 引用 [[不存在页面]] 结束
"#;

fn rich_payload() -> CapturePayload {
    CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/a_(b)".into(),
            title: "富文本标题".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: RICH_MARKDOWN.into(),
            html: "<p>富文本标题</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn export_rich(include_highlights: bool) -> QuietMarkdownExport {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let mut payload = rich_payload();
    payload.article.as_mut().unwrap().markdown = RICH_MARKDOWN.to_string();
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    // 高亮故意乱序写入，导出时应按 start 排序。
    backend
        .patch(
            &id,
            &Patch {
                tags: Some(vec!["算法".into(), "测试".into()]),
                note: Some("备注第一行\n# 不该是标题\n- 不该是列表".into()),
                highlights: Some(vec![
                    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl_2".into(),
                        start: 120,
                        end: 130,
                        quote: "[!NOTE] 第二段引文\n[[也不存在]]".into(),
                        color: "yellow".into(),
                        note: "批注第二行\n# 续行不是标题".into(),
                        created_at: 2,
                    },
                    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl_1".into(),
                        start: 10,
                        end: 20,
                        quote: "💡 第一段引文".into(),
                        color: "green".into(),
                        note: String::new(),
                        created_at: 1,
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, ItemKind::Article);
    assert_eq!(item.tags, vec!["测试".to_string(), "算法".to_string()]);
    backend.export_quiet_markdown(&id, include_highlights).unwrap()
}

fn assert_no_wiki_link(markdown: &str) {
    let bytes = markdown.as_bytes();
    for (idx, _) in markdown.match_indices("[[") {
        let mut from = idx.saturating_sub(12);
        while !markdown.is_char_boundary(from) {
            from += 1;
        }
        let mut to = (idx + 12).min(markdown.len());
        while !markdown.is_char_boundary(to) {
            to -= 1;
        }
        assert!(
            idx > 0 && bytes[idx - 1] == b'\\',
            "未中和的 wiki 链接：…{}…",
            &markdown[from..to]
        );
    }
}

#[test]
fn quiet_markdown_survives_every_content_kind() {
    let export = export_rich(true);
    let md = &export.markdown;

    // 1) [[…]] 全部中和（否则 Quiet 会 not_found 中止整篇导入）
    assert!(md.contains("\\[[不存在页面]]"), "{md}");
    assert_no_wiki_link(md);

    // 2) 块级公式末行的闭合 $$ 拆到独立行
    assert!(md.contains("$$\na=1\nb=2\n$$"), "{md}");
    // 3) 矩阵 \\ 紧跟字母命令补空格
    assert!(md.contains("\\\\ alpha"), "{md}");
    // 4) 行内公式紧邻汉字补安全空格
    assert!(md.contains("中文公式 $E=mc^2$ 紧邻汉字"), "{md}");

    // 5) 表格单元格里的竖线补转义（列数不变）
    assert!(md.contains("`a \\| b`"), "{md}");
    assert!(md.contains("`x \\| y`"), "{md}");
    let row = md
        .lines()
        .find(|line| line.contains("`a \\| b`"))
        .expect("表格行");
    let pipes = row
        .as_bytes()
        .iter()
        .enumerate()
        .filter(|(idx, byte)| **byte == b'|' && (*idx == 0 || row.as_bytes()[idx - 1] != b'\\'))
        .count();
    assert_eq!(pipes, 3, "表格行应保持 2 列：{row}");

    // 6) 4 空格缩进代码块转围栏
    assert!(md.contains("```\n第一行 echo\n第二行 log\n```"), "{md}");

    // 7) <details>/<sup>/实体 收敛成可读 Markdown
    assert!(md.contains("**更多**"), "{md}");
    assert!(md.contains("细节 & 其他"), "{md}");
    assert!(!md.contains("&amp;"), "{md}");
    assert!(!md.contains("<details"), "{md}");
    assert!(!md.contains("<sup>"), "{md}");

    // 8) 分隔线归一到 ---（Quiet 只认 3 个连字符）
    assert!(!md.contains("-------"), "{md}");
    assert!(md.contains("\n---\n"), "{md}");

    // 9) 自动链接与引用式链接都变成行内链接；含 ) 的目标要编码
    assert!(md.contains("(https://example.com/a_%28b%29)"), "{md}");
    assert!(md.contains("[文字](https://example.com/target)"), "{md}");
    assert!(!md.contains("[ref]:"), "{md}");

    // 10) 元信息：标签 + 剪藏日期 + 原文链接
    assert!(md.contains("标签：测试、算法"), "{md}");
    assert!(md.contains("剪藏：20"), "{md}");
    assert!(md.contains("原文：["), "{md}");

    // 高亮按 start 排序、Callout 被中和、续行不污染大纲
    let first = md.find("第一段引文").unwrap();
    let second = md.find("第二段引文").unwrap();
    assert!(first < second, "高亮应按 start 排序：{md}");
    assert!(md.contains("> \u{200b}💡 第一段引文"), "{md}");
    assert!(md.contains("> \\[!NOTE] 第二段引文"), "{md}");
    assert!(md.contains("\\[[也不存在]]"), "{md}");
    assert!(md.contains("\\# 续行不是标题"), "{md}");

    // 备注里的块语法被转义
    assert!(md.contains("## 备注"), "{md}");
    assert!(md.contains("\\# 不该是标题"), "{md}");
    assert!(md.contains("\\- 不该是列表"), "{md}");

    // 正文标题整体降级，避免与上方章节倒挂
    assert!(!md.contains("\n# 富文本标题"), "{md}");
    assert!(md.contains("## 富文本标题"), "{md}");
    assert!(md.contains("### 行内与块级公式"), "{md}");
}

#[test]
fn quiet_markdown_skips_highlights_when_disabled() {
    let export = export_rich(false);
    assert!(!export.markdown.contains("划词高亮与批注"), "{}", export.markdown);
    assert!(!export.markdown.contains("第一段引文"), "{}", export.markdown);
}

#[test]
fn quiet_markdown_falls_back_on_empty_body() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/empty".into(),
            title: "空正文".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: String::new(),
            html: String::new(),
            text: "摘要 [[不存在的页面]] 结尾".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let export = backend.export_quiet_markdown(&id, true).unwrap();
    let md = &export.markdown;
    assert!(!md.trim().is_empty(), "空正文不应写出空白文档");
    assert!(md.contains("未提取到文字内容"), "{md}");
    assert!(md.contains("https://example.com/empty"), "{md}");
    assert!(
        md.contains("\\[[不存在的页面]]"),
        "空正文摘要也要中和 wiki 链接：{md}"
    );
}

#[test]
fn quiet_xml_keeps_quiet_docxml_shapes() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let source_markdown = concat!(
        "# 标题\n\n",
        "- [ ] 待办甲\n- [x] 待办乙\n\n",
        "```rust\nfn main() {}\n```\n\n",
        "行内 $a^2$ 公式\n\n",
        "$$\nx=1\ny=2\n$$\n\n",
        "![](https://cdn.example.com/a.png)\n\n",
        "段落文字 ![图](https://cdn.example.com/b.png) 收尾\n"
    );
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/xml".into(),
            title: "XML 形态".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: source_markdown.into(),
            html: "<p>标题</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![{
                    let start = source_markdown.find("待办甲").unwrap();
                    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl".into(),
                        start,
                        end: start + "待办甲".len(),
                        quote: "待办甲".into(),
                        color: "yellow".into(),
                        note: "批注".into(),
                        created_at: 1,
                    }
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    let quiet = backend.export_quiet(&id).unwrap();
    let xml = &quiet.xml;
    assert!(xml.contains("<latex>a^2</latex>"), "{xml}");
    assert!(xml.contains("<latex>\nx=1\ny=2\n</latex>"), "{xml}");
    assert!(xml.contains("<pre lang=\"rust\"><code>"), "{xml}");
    assert!(xml.contains("<checkbox done=\"false\">"), "{xml}");
    assert!(xml.contains("<checkbox done=\"true\">"), "{xml}");
    assert!(
        xml.contains("<a href=\"https://example.com/xml\">"),
        "来源要用可点击链接：{xml}"
    );
    assert!(
        xml.contains("<span background-color=\"light-yellow\">待办甲</span>"),
        "划词应在原位落色：{xml}"
    );
    assert!(!xml.contains("划词高亮与批注"), "默认不再写文首汇总：{xml}");
    // 图片必须是块级元素，不能嵌在 <p> 里
    assert!(!xml.contains("<p><img"), "{xml}");
    // 结构与 Quiet 的 docxml 解析兼容
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(error) => panic!("Quiet XML 解析失败：{error}\n{xml}"),
        }
    }
}

#[test]
fn quiet_markdown_export_is_searchable_after_rescan() {
    // 清洗只影响导出文本，不影响库内正文与索引。
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let report = backend.save_capture(&rich_payload(), &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let export = backend.export_quiet_markdown(&id, true).unwrap();
    assert!(export.title.contains("富文本标题"));
    let mut filter = Filter::default();
    filter.text = "紧邻汉字".into();
    let page = backend.query(&filter, Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
}

fn export_xml_for(markdown: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            // 不带来源链接，断言只看正文结构。
            url: String::new(),
            title: "XML 结构".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: String::new(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let quiet = backend.export_quiet(&id).unwrap();
    let xml = quiet.xml.clone();
    let mut reader = quick_xml::Reader::from_str(&xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(error) => panic!("Quiet XML 结构非法：{error}\n{xml}"),
        }
    }
    xml
}

#[test]
fn quiet_xml_unwraps_image_links_to_block_images() {
    // 链接包图：`<a>` 不能包住块级 `<img/>`
    let xml = export_xml_for("[![封面](https://cdn.example.com/a.png)](https://example.com/post)\n");
    assert!(xml.contains("<img src=\"https://cdn.example.com/a.png\" align=\"center\"/>"), "{xml}");
    // 包住图片的链接被解包，不产生任何 `<a>` 包裹或交叉标签
    assert!(!xml.contains("https://example.com/post"), "包图链接应被解包：{xml}");
    assert!(!xml.contains("<p><img"), "图片不能嵌在段落里：{xml}");
    assert!(!xml.contains("</p><img/></a>"), "{xml}");
    assert_eq!(
        xml.matches("<a ").count(),
        xml.matches("</a>").count(),
        "标签必须成对：{xml}"
    );
}

#[test]
fn quiet_xml_reopens_paragraph_after_inline_image() {
    let xml = export_xml_for("段落文字 ![图](https://cdn.example.com/b.png) 收尾\n");
    assert!(xml.contains("<p>段落文字"), "{xml}");
    assert!(xml.contains("</p><img"), "图片前必须先把段落收尾：{xml}");
    assert!(xml.contains("<img src=\"https://cdn.example.com/b.png\" align=\"center\"/>"), "{xml}");
    assert!(
        xml.contains("<p> 收尾</p>") || xml.contains("<p>收尾</p>"),
        "图片后的文字必须重新包进段落：{xml}"
    );
    assert!(!xml.contains("<p><img"), "{xml}");
}

#[test]
fn quiet_markdown_image_neutralizes_wiki_and_encodes_source() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let src = tmp.path().join("src").join("old.png");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    // 1x1 PNG
    let bytes = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    use std::io::Write as _;
    let mut f = std::fs::File::create(&src).unwrap();
    f.write_all(&base64_decode(bytes)).unwrap();
    drop(f);
    backend
        .import(vec![ImportSource::Paths(vec![src])], &mut |_| {})
        .unwrap();
    let id = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 1)
        .unwrap()
        .items[0]
        .id
        .clone();
    backend
        .patch(
            &id,
            &Patch {
                note: Some("备注 [[不存在的页面]] 结尾".into()),
                source_url: Some("https://example.com/a_(b)".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let export = backend.export_quiet_markdown(&id, true).unwrap();
    let md = &export.markdown;
    assert!(md.contains("\\[[不存在的页面]]"), "单图备注也要中和 wiki 链接：{md}");
    assert!(
        md.contains("https://example.com/a_%28b%29"),
        "来源链接的括号要编码：{md}"
    );
}

fn base64_decode(input: &str) -> Vec<u8> {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0u32;
    for ch in input.bytes() {
        if ch == b'=' {
            break;
        }
        let Some(value) = table.iter().position(|c| *c == ch) else {
            continue;
        };
        buf = (buf << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

#[test]
fn quiet_xml_keeps_inline_tags_nested_legally() {
    // 粗体/斜体包裹链接文字
    let xml = export_xml_for("[**粗体**](https://example.com/a)\n");
    assert!(xml.contains("<a href=\"https://example.com/a\"><strong>粗体</strong></a>"), "{xml}");
    assert!(!xml.contains("<strong><a"), "`<a>` 必须在 `<strong>` 外层：{xml}");

    let xml = export_xml_for("[*斜体*](https://example.com/b)\n");
    assert!(xml.contains("<a href=\"https://example.com/b\"><em>斜体</em></a>"), "{xml}");

    let xml = export_xml_for("[~~删除~~](https://example.com/c)\n");
    assert!(xml.contains("<a href=\"https://example.com/c\"><s>删除</s></a>"), "{xml}");
}

#[test]
fn quiet_xml_breaks_link_around_block_image_legally() {
    let xml = export_xml_for("[前缀 ![图](https://cdn.example.com/a.png) 后缀](https://example.com/d)\n");
    assert!(xml.contains("<img src=\"https://cdn.example.com/a.png\" align=\"center\"/>"), "{xml}");
    assert!(!xml.contains("<p><img"), "{xml}");
    assert!(
        xml.contains("<a href=\"https://example.com/d\">前缀 </a>")
            || xml.contains("<a href=\"https://example.com/d\">前缀"),
        "图片前的文字要正常收尾：{xml}"
    );
    assert!(
        xml.contains("<a href=\"https://example.com/d\"> 后缀</a>")
            || xml.contains("<a href=\"https://example.com/d\">后缀</a>"),
        "图片后的文字要重开链接：{xml}"
    );
    assert_eq!(xml.matches("<a ").count(), xml.matches("</a>").count(), "{xml}");
}

#[test]
fn quiet_xml_breaks_style_around_block_image_legally() {
    let xml = export_xml_for("**前 ![图](https://cdn.example.com/b.png) 后**\n");
    assert!(xml.contains("<img src=\"https://cdn.example.com/b.png\" align=\"center\"/>"), "{xml}");
    assert!(xml.contains("<p><strong>前 </strong></p>"), "{xml}");
    assert!(
        xml.contains("<p><strong> 后</strong></p>") || xml.contains("<p><strong>后</strong></p>"),
        "图片后要重开粗体：{xml}"
    );
    // 纯图片包裹不该留下空标签
    let pure = export_xml_for("[**![图](https://cdn.example.com/c.png)**](https://example.com/e)\n");
    assert!(pure.contains("<img src=\"https://cdn.example.com/c.png\" align=\"center\"/>"), "{pure}");
    assert!(!pure.contains("<strong></strong>"), "{pure}");
    assert!(!pure.contains("<em></em>"), "{pure}");
    assert!(!pure.contains("<p></p>"), "{pure}");
}

#[test]
fn quiet_xml_never_opens_paragraph_outside_paragraphs() {
    // 标题 / 列表项 / 表格单元格里没有 `<p>` 可补，图片前后都不能出现 `<p>`
    for (label, md) in [
        (
            "标题",
            "# 前 ![图](https://cdn.example.com/h.png) 后\n",
        ),
        (
            "列表",
            "- 前 ![图](https://cdn.example.com/l.png) 后\n",
        ),
        (
            "表格",
            "| 列 |\n| --- |\n| [前 ![图](https://cdn.example.com/t.png) 后](https://example.com/t) |\n",
        ),
    ] {
        let xml = export_xml_for(md);
        // 跳过文首元信息引用块，只看正文块。
        let body = xml.split("</blockquote>").nth(1).unwrap_or(&xml);
        assert!(xml.contains("<img src=\"https://cdn.example.com/"), "{label}：{xml}");
        assert!(!body.contains("<p>"), "{label} 里不该出现 <p>：{xml}");
        assert!(!body.contains("<p "), "{label} 里不该出现 <p>：{xml}");
    }
    // 行内图片后面还有文字，也要留在原来的块里
    let xml = export_xml_for("## 前 ![图](https://cdn.example.com/h2.png) 后\n");
    assert!(xml.contains("<h2>前 <img src=\"https://cdn.example.com/h2.png\" align=\"center\"/> 后</h2>"), "{xml}");
}

#[test]
fn quiet_xml_breaks_inline_around_display_math_legally() {
    let xml = export_xml_for("**前 $$x+1$$ 后**\n");
    assert!(xml.contains("<latex>x+1</latex>"), "{xml}");
    assert!(!xml.contains("<strong><p"), "{xml}");
    assert!(!xml.contains("<p><strong>前 <p"), "{xml}");
    // 段落被公式切成两段，粗体各自闭合
    assert!(xml.contains("<p><strong>前 </strong></p>"), "{xml}");
    assert!(
        xml.contains("<p><strong> 后</strong></p>") || xml.contains("<p><strong>后</strong></p>"),
        "{xml}"
    );

    let xml = export_xml_for("[前缀 $$y-1$$ 后缀](https://example.com/m)\n");
    assert!(xml.contains("<latex>y-1</latex>"), "{xml}");
    assert_eq!(xml.matches("<a ").count(), xml.matches("</a>").count(), "{xml}");
}

#[test]
fn quiet_xml_highlights_stay_inline_and_report_unplaced() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let markdown = "开头 黄色 与 **粗体绿** 和 [蓝链](https://example.com) 结尾。\n\n第二段 pink。\n\n```\ncode段\n```\n";
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/hl".into(),
            title: "高亮".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.into(),
            html: "<p>高亮</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let hl = |quote: &str, color: &str, note: &str| {
        let start = markdown.find(quote).unwrap();
        Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: format!("hl_{quote}"),
            start,
            end: start + quote.len(),
            quote: quote.into(),
            color: color.into(),
            note: note.into(),
            created_at: 1,
        }
    };
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![
                    hl("黄色", "yellow", "第一条"),
                    hl("粗体绿", "green", ""),
                    hl("蓝链", "blue", "链接批注"),
                    hl("pink", "pink", "粉色"),
                ]),
                ..Default::default()
            },
        )
        .unwrap();

    let exp = backend.export_quiet_docxml(&id, true).unwrap();
    assert!(exp.unplaced.is_empty(), "普通段落应全部原位：{:?}", exp.unplaced);
    assert!(
        exp.xml
            .contains("开头 <span background-color=\"light-yellow\">黄色</span> 与"),
        "{}",
        exp.xml
    );
    assert!(
        exp.xml
            .contains("<strong><span background-color=\"light-green\">粗体绿</span></strong>"),
        "粗体里的高亮必须合法嵌套：{}",
        exp.xml
    );
    assert!(
        exp.xml
            .contains("<a href=\"https://example.com\"><span background-color=\"light-blue\">蓝链</span></a>"),
        "链接里的高亮必须合法嵌套：{}",
        exp.xml
    );
    assert!(exp.xml.contains("background-color=\"light-red\""), "{}", exp.xml);
    assert!(!exp.xml.contains("划词高亮与批注"), "{}", exp.xml);

    // 关闭开关：一个 color span 都不应出现。
    let off = backend.export_quiet_docxml(&id, false).unwrap();
    assert!(!off.xml.contains("background-color="), "{}", off.xml);

    // 代码块里的划词无法落色：必须进 unplaced，交给导出层兜底。
    let code_start = markdown.find("code段").unwrap();
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                    id: "hl_code".into(),
                    start: code_start,
                    end: code_start + "code段".len(),
                    quote: "code段".into(),
                    color: "yellow".into(),
                    note: "代码兜底".into(),
                    created_at: 2,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    let only = backend.export_quiet_docxml(&id, true).unwrap();
    assert_eq!(only.unplaced, vec![0]);
}

fn export_xml_with(
    markdown: &str,
    title: &str,
    note: &str,
    source_url: &str,
    author: Option<&str>,
    highlights: Vec<Highlight>,
) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: source_url.into(),
            title: title.into(),
            author: author.map(str::to_string),
            published_at: Some("2026-12-01".into()),
            excerpt: Some("摘要文字".into()),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.into(),
            html: String::new(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    backend
        .patch(
            &id,
            &Patch {
                note: Some(note.into()),
                tags: Some(vec!["标签甲".into(), "标签乙".into()]),
                highlights: Some(highlights),
                ..Default::default()
            },
        )
        .unwrap();
    backend.export_quiet(&id).unwrap().xml
}

#[test]
fn quiet_xml_keeps_metadata_note_html_and_dedupes_title() {
    let md = "# 元信息标题\n\n正文第一段。\n\n<details><summary>更多</summary>细节 &amp; 其他 E=mc<sup>2</sup></details>\n";
    let xml = export_xml_with(md, "元信息标题", "备注第一行\n备注第二行", "https://example.com/a", Some("作者甲"), vec![]);
    assert!(!xml.contains("<h1>元信息标题</h1>"), "重复标题应去掉：{xml}");
    assert!(xml.contains("作者：作者甲"), "{xml}");
    assert!(xml.contains("日期：2026-12-01"), "{xml}");
    assert!(xml.contains("标签：标签乙、标签甲") || xml.contains("标签：标签甲、标签乙"), "{xml}");
    assert!(xml.contains("<a href=\"https://example.com/a\">原文：https://example.com/a</a>"), "{xml}");
    assert!(xml.contains("<h2>备注</h2>"), "{xml}");
    assert!(xml.contains("备注第二行"), "{xml}");
    assert!(xml.contains("更多"), "details 应展开：{xml}");
    assert!(xml.contains("细节 &amp; 其他 E=mc2"), "HTML 标签应展开：{xml}");
    assert!(!xml.contains("<details"), "{xml}");
    assert!(!xml.contains("<sup>"), "{xml}");

    // 标题行被等长遮掉后，后续划词偏移不能漂移。
    let md = "# 同一个标题\n\n正文 黄色 结尾。\n";
    let start = md.find("黄色").unwrap();
    let xml = export_xml_with(md, "同一个标题", "", "", None, vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
        id: "hl".into(), start, end: start + "黄色".len(), quote: "黄色".into(),
        color: "blue".into(), note: String::new(), created_at: 1,
    }]);
    assert!(xml.contains("<span background-color=\"light-blue\">黄色</span>"), "{xml}");
    assert!(xml.contains("正文 "), "{xml}");
}

#[test]
fn duplicate_title_only_masks_the_first_heading() {
    let md = "# 重复标题\n\n# 重复标题\n\n正文。\n";
    let xml = export_xml_with(md, "重复标题", "", "", None, vec![]);
    assert_eq!(xml.matches("<h1>重复标题</h1>").count(), 1, "{xml}");
}

#[test]
fn quiet_xml_empty_article_gets_excerpt_fallback() {
    let xml = export_xml_with("", "空文章", "", "", None, vec![]);
    assert!(xml.contains("网页正文未提取到文字内容"), "{xml}");
    assert!(xml.contains("摘要：摘要文字"), "{xml}");
}

#[test]
fn quiet_xml_highlight_across_strong_and_link_stays_well_formed() {
    let md = "开头 **粗体跨** 与 [链接跨](https://example.com/x) 结尾\n";
    let start = md.find("开头").unwrap();
    let end = md.find("结尾").unwrap() + "结尾".len();
    let xml = export_xml_with(
        md,
        "交叉样式",
        "",
        "https://example.com",
        None,
        vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: "hl".into(),
            start,
            end,
            quote: "开头 粗体跨 与 链接跨 结尾".into(),
            color: "yellow".into(),
            note: "批注".into(),
            created_at: 1,
        }],
    );
    let mut reader = quick_xml::Reader::from_str(&xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(error) => panic!("跨样式划词生成了非法 XML：{error}\n{xml}"),
        }
    }
    assert!(xml.contains("<span background-color=\"light-yellow\">"), "{xml}");
    assert!(xml.contains("<strong>"), "{xml}");
    assert!(xml.contains("<a href=\"https://example.com/x\">"), "{xml}");
    assert_eq!(xml.matches("<span ").count(), xml.matches("</span>").count(), "{xml}");
}

#[test]
fn quiet_xml_keeps_quotes_dashes_entities_and_chinese_under_highlights() {
    let md = "引号 \"hello\" 与 'x'，破折 -- 长破折 ---，实体 &copy; &mdash; 中文。\n";
    // 只高亮末尾中文：前半段的引号/破折/实体不能被映射逻辑吞掉。
    let start = md.find("中文").unwrap();
    let end = start + "中文".len();
    let xml = export_xml_with(
        md,
        "标点与实体",
        "",
        "",
        None,
        vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: "hl".into(),
            start,
            end,
            quote: "中文".into(),
            color: "green".into(),
            note: String::new(),
            created_at: 1,
        }],
    );
    for needle in ["&quot;hello&quot;", "&apos;x&apos;", "--", "---", "©", "—", "中文"] {
        assert!(xml.contains(needle), "高亮导出吞掉了 {needle:?}：{xml}");
    }
    assert!(xml.contains("background-color=\"light-green\""), "{xml}");

    // 整段都在高亮内时，映射也不能吞掉引号/破折/实体。
    let all_start = md.find("引号").unwrap();
    let all_end = md.find("中文").unwrap() + "中文".len();
    let xml = export_xml_with(md, "标点与实体", "", "", None, vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
        id: "all".into(), start: all_start, end: all_end,
        quote: "引号 \"hello\" 与 'x'，破折 -- 长破折 ---，实体 © — 中文".into(),
        color: "yellow".into(), note: String::new(), created_at: 1,
    }]);
    for needle in ["&quot;hello&quot;", "&apos;x&apos;", "--", "---", "©", "—", "中文"] {
        assert!(xml.contains(needle), "整段高亮吞掉了 {needle:?}：{xml}");
    }
}

#[test]
fn quiet_xml_highlight_across_emphasis_strike_and_code_stays_well_formed() {
    for (md, marker) in [
        ("前 *斜体跨* 后\n", "<em>"),
        ("前 ~~删除跨~~ 后\n", "<s>"),
        ("前 `代码跨` 后\n", "<code>"),
    ] {
        let start = md.find('前').unwrap();
        let end = md.find('后').unwrap() + '后'.len_utf8();
        let xml = export_xml_with(md, "样式边界", "", "", None, vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: "hl".into(), start, end, quote: md[start..end].into(),
            color: "blue".into(), note: String::new(), created_at: 1,
        }]);
        let mut reader = quick_xml::Reader::from_str(&xml);
        loop {
            match reader.read_event() {
                Ok(quick_xml::events::Event::Eof) => break,
                Ok(_) => {}
                Err(error) => panic!("{marker} 边界生成了非法 XML：{error}\n{xml}"),
            }
        }
        assert!(xml.contains(marker), "{md}: {xml}");
    }
}

#[test]
fn quiet_xml_note_and_body_h1_closes_matching_heading() {
    let md = "# 文章标题\n\n# 章节一\n\n正文。\n";
    let xml = export_xml_with(md, "文章标题", "备注内容", "", None, vec![]);
    assert!(xml.contains("<h2>章节一</h2>"), "{xml}");
    assert!(!xml.contains("</h1>"), "降级标题不能留 </h1>：{xml}");
    let mut reader = quick_xml::Reader::from_str(&xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(error) => panic!("备注 + H1 生成非法 XML：{error}\n{xml}"),
        }
    }
}
