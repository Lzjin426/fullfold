//! `quiet_cli` 解析、图片暂存与真实 Quiet CLI 端到端集成测试。

#![cfg(not(target_family = "wasm"))]

use std::path::{Path, PathBuf};

use fullfold_app::quiet_cli::*;

fn tiny_png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}


#[test]
fn classifies_quiet_errors_for_entry_hints() {
    assert_eq!(
        classify_error("无法启动 quiet CLI（/tmp/quiet）：系统找不到指定的文件。"),
        QuietErrorKind::NotInstalled
    );
    assert_eq!(
        classify_error("Quiet CLI 报错：no document \"x.xml\""),
        QuietErrorKind::DocMissing
    );
    assert_eq!(
        classify_error("Quiet CLI 报错：error[usage]: unknown command \"comment\""),
        QuietErrorKind::OldVersion
    );
    assert_eq!(
        classify_error("Quiet CLI 超时（30s 未返回）"),
        QuietErrorKind::Timeout
    );
    assert_eq!(classify_error("Quiet CLI 执行失败：permission denied"), QuietErrorKind::Other);
}

#[test]
fn parses_new_rev_from_changes() {
    let out = "{\"changes\":[{\"path\":\"a.xml\",\"rev_before\":\"old\",\"rev\":\"new1\"}]}";
    assert_eq!(parse_new_rev(out), "new1");
    assert_eq!(parse_new_rev("not json"), "");
    assert_eq!(parse_new_rev("{\"changes\":[{\"path\":\"a.xml\"}]}"), "");
}

#[test]
fn comment_unsupported_only_matches_missing_command() {
    assert!(comment_unsupported(
        "Quiet CLI 报错：error[usage]: unknown command \"comment\""
    ));
    assert!(comment_unsupported("不是有效命令"));
    assert!(comment_unsupported("no command: comment"));
    assert!(!comment_unsupported(
        "Quiet CLI 执行失败：error[bad_args]: a quote block takes comments as a whole: leave out --quote"
    ));
    assert!(!comment_unsupported("Quiet CLI 执行失败：permission denied"));
}

#[test]
fn quote_root_inline_quote_rejection_is_classified_separately() {
    let err = "Quiet CLI 执行失败：error[bad_args]: a quote block takes comments as a whole: leave out --quote";
    assert!(quote_block_rejects_inline_quote(err));
    assert!(!quote_block_rejects_inline_quote(
        "Quiet CLI 报错：error[usage]: unknown command \"comment\""
    ));
    assert!(!quote_block_rejects_inline_quote("Quiet CLI 执行失败：permission denied"));
}

#[test]
fn parses_libraries_and_folders_json() {
    let libs_json = r#"{"folders":[{"name":"doc","path":"/Users/a/doc","key":"k1","default":true,"available":true}]}"#;
    let libs = parse_libraries_json(libs_json).unwrap();
    assert_eq!(libs.len(), 1);
    assert_eq!(libs[0].name, "doc");
    assert!(libs[0].is_default);

    let folders_json = r#"[
        {"path":"doc/00-inbox","id":"1","title":"00-inbox","kind":"folder"},
        {"path":"doc/01-project/romax","id":"2","title":"romax","kind":"folder"}
    ]"#;
    let folders = parse_folders_json(folders_json, "doc").unwrap();
    assert_eq!(folders.len(), 2);
    assert_eq!(folders[0].depth, 0);
    assert_eq!(folders[1].depth, 1);
    assert_eq!(folders[1].path, "doc/01-project/romax");
}

#[test]
fn sanitizes_quiet_titles_without_killing_punctuation() {
    // 换行/控制字符清掉，可读标点保留（Quiet 自己做文件名映射）
    assert_eq!(sanitize_quiet_title("  a/b:c*d\ne "), "a/b:c*d e");
    assert_eq!(sanitize_quiet_title("   "), "未命名剪藏");
    assert_eq!(sanitize_quiet_title("标题\u{7}\u{1b}"), "标题");
    // 截断不切碎 ZWJ emoji
    let family = "👨\u{200d}👩\u{200d}👧";
    let title = format!("{}{}", "字".repeat(79), family);
    let out = sanitize_quiet_title(&title);
    assert!(out.ends_with("👨"), "不应留下半个 ZWJ 序列：{out}");
}

#[test]
fn picks_created_path_from_double_json_output() {
    let out = concat!(
        "{\"key\":\"d1\",\"path\":\"inbox/旧名.xml\",\"title\":\"旧名\",\"new\":true, \"changes\":[{\"path\":\"inbox/旧名.xml\",\"action\":\"created\",\"rev\":\"a\"}],\"committed\":true}\n",
        "{\"key\":\"d1\",\"path\":\"inbox/新名.xml\",\"title\":\"新名\",\"new\":true, \"changes\":[{\"path\":\"inbox/新名.xml\",\"action\":\"created\",\"rev\":\"b\"}],\"committed\":true}\n",
        "{\"opened\":true}\n"
    );
    assert_eq!(
        extract_created_path(out).as_deref(),
        Some("inbox/旧名.xml"),
        "应逐个 JSON 取 created 的真实路径"
    );
    // 只有重名才会 path 与 changes 不一致：以 changes 为准
    let renamed = "{\"path\":\"inbox/标题.xml\",\"changes\":[{\"path\":\"inbox/标题 1.xml\",\"action\":\"created\"}]}";
    assert_eq!(
        extract_created_path(renamed).as_deref(),
        Some("inbox/标题 1.xml")
    );
    // 美化过的多行 JSON 也要能解析（流式反序列化）
    let pretty = "{\n  \"path\": \"inbox/旧名.xml\",\n  \"changes\": [\n    {\"path\": \"inbox/新名.xml\", \"action\": \"created\"}\n  ]\n}";
    assert_eq!(
        extract_created_path(pretty).as_deref(),
        Some("inbox/新名.xml")
    );
    assert!(extract_created_path("not json").is_none());
}


#[test]
fn stage_dir_skips_spaced_temp() {
    // 本机真实环境：暂存目录整条路径必须无空格
    let dir = create_clean_stage_dir().expect("应能创建暂存目录");
    let text = dir.to_string_lossy().to_string();
    assert!(
        !text.chars().any(is_quiet_unsafe_path_char),
        "暂存目录整条路径不能有空格/括号等字符：{text}"
    );
    assert!(dir.is_dir());
    let _ = std::fs::remove_dir_all(&dir);

    // %TEMP% 含空格（如 C:\\Users\\Alice Smith\\AppData\\Local\\Temp）时必须回退
    let spaced = std::env::temp_dir()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("Alice Smith");
    let clean_base = clean_test_base().expect("需要一个可写的无空格目录做基准");
    let clean = clean_base.join("fullfold_stage_probe");
    let picked = create_stage_dir_in(vec![spaced.clone(), clean.clone()], 987_654_321)
        .expect("应回退到无空格目录");
    let picked_text = picked.to_string_lossy().replace('\\', "/");
    let clean_text = clean.to_string_lossy().replace('\\', "/");
    assert!(
        picked_text.starts_with(&clean_text),
        "应跳过含空格的候选目录：{picked_text} 不在 {clean_text}"
    );
    let _ = std::fs::remove_file(picked.join("probe"));
    let _ = std::fs::remove_dir_all(&picked);
    let _ = std::fs::remove_dir_all(&clean);
    let _ = std::fs::remove_dir_all(&clean_base);
    assert!(
        !clean_base.exists(),
        "单测不应遗留临时目录：{}",
        clean_base.display()
    );

    // 只有含空格的候选目录时宁可不暂存，也不能把坏路径交给 Quiet
    assert!(create_stage_dir_in(vec![spaced], 42).is_none());
}

/// 单测用：在可写的无空格父目录下新建一个唯一工作目录；调用方负责删除。
///
/// 不依赖具体盘符或用户名，也不只看目录是否存在：会真的写入一个探针文件确认可写。
fn clean_test_base() -> Option<PathBuf> {
    let mut parents = vec![std::env::temp_dir()];
    #[cfg(target_os = "windows")]
    {
        if let Some(program_data) = std::env::var_os("ProgramData") {
            parents.push(PathBuf::from(program_data));
        }
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            parents.push(PathBuf::from(system_root).join("Temp"));
        }
        if let Ok(drive) = std::env::var("SystemDrive") {
            parents.push(PathBuf::from(format!("{drive}\\")));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        parents.push(PathBuf::from("/tmp"));
    }
    for parent in parents {
        if parent.to_string_lossy().chars().any(is_quiet_unsafe_path_char) {
            continue;
        }
        if std::fs::create_dir_all(&parent).is_err() {
            continue;
        }
        let base = parent.join(format!("fullfold-stage-test-{}", std::process::id()));
        // 清掉上次异常退出可能留下的同名目录，保证本次从干净状态开始。
        let _ = std::fs::remove_dir_all(&base);
        if std::fs::create_dir(&base).is_err() {
            continue;
        }
        // 真正写一个探针文件确认可写，而不是只看目录是否存在。
        let probe = base.join("writable-probe");
        if std::fs::write(&probe, b"ok").is_err() {
            let _ = std::fs::remove_dir_all(&base);
            continue;
        }
        let _ = std::fs::remove_file(&probe);
        return Some(base);
    }
    None
}

#[test]
fn decodes_encoded_image_destinations() {
    assert_eq!(
        percent_decode_path("C:\\图库\\pic %281%29.png"),
        "C:\\图库\\pic (1).png"
    );
    assert_eq!(percent_decode_path("C:\\a%20b.png"), "C:\\a b.png");
    // 其它百分号原样保留（文件名里本来就有 % 的情况）
    assert_eq!(percent_decode_path("C:\\100%.png"), "C:\\100%.png");
}

#[test]
fn detects_which_images_need_conversion() {
    assert!(needs_png_conversion(Path::new("/tmp/a.tiff")));
    assert!(needs_png_conversion(Path::new("/tmp/a.ico")));
    assert!(needs_png_conversion(Path::new("/tmp/a.svg")));
    assert!(!needs_png_conversion(Path::new("/tmp/a.PNG")));
    assert!(!needs_png_conversion(Path::new("/tmp/a.jpeg")));
    assert!(!needs_png_conversion(Path::new("/tmp/a.webp")));
    assert!(!needs_png_conversion(Path::new("/tmp/a.bmp")));
}

#[test]
fn stages_encoded_paren_image_in_space_free_dir() {
    let base = temp_dir("paren");
    // 目录本身没有空格，只有文件名含括号
    let img_dir = base.join("图库无空格");
    std::fs::create_dir_all(&img_dir).unwrap();
    let img = img_dir.join("pic(1).png");
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        2,
        2,
        image::Rgba([10, 20, 30, 255]),
    ))
    .save_with_format(&img, image::ImageFormat::Png)
    .unwrap();

    let raw = img.to_string_lossy().replace('\\', "/");
    let encoded = raw.replace('(', "%28").replace(')', "%29");
    for dest in [raw.clone(), encoded.clone()] {
        let md = format!("![p]({dest})\n");
        let (rewritten, guard) = stage_images_for_quiet(&md);
        let guard = guard.expect("含括号的图片必须暂存，否则 Quiet 会截断路径破图");
        let line = rewritten.lines().next().unwrap().to_string();
        assert!(line.starts_with("![p]("), "{line}");
        let staged = line
            .trim_start_matches("![p](")
            .trim_end_matches(')')
            .to_string();
        assert!(
            !staged.chars().any(is_quiet_unsafe_path_char),
            "暂存路径不应含括号/空格：{staged}"
        );
        assert!(staged.ends_with(".png"), "{staged}");
        assert!(Path::new(&staged).is_file(), "暂存文件应存在：{staged}");
        assert_eq!(image::open(&staged).unwrap().width(), 2);
        drop(guard);
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn truncates_titles_without_breaking_emoji_or_accents() {
    // 没超长：原样返回，不剥修饰符
    assert_eq!(truncate_graphemes("总结 ❤️", 80), "总结 ❤️");
    assert_eq!(truncate_graphemes("点赞 👍🏽", 80), "点赞 👍🏽");
    assert_eq!(truncate_graphemes("cafe\u{301}", 80), "cafe\u{301}");
    assert_eq!(truncate_graphemes("🇨🇳 国旗", 80), "🇨🇳 国旗");

    // 超长且切在修饰符/ZWJ 上：安全回退
    // 只丢变体选择符，基字符保留（仍是可读的心形）
    assert_eq!(truncate_graphemes("ab❤️", 3), "ab❤");
    assert_eq!(truncate_graphemes("ab👍🏽", 3), "ab👍");
    assert_eq!(truncate_graphemes("ab\u{200d}cd", 3), "ab");
    // 国旗不能只剩半边
    assert_eq!(truncate_graphemes("🇨🇳x", 1), "");
    assert_eq!(truncate_graphemes("a🇨🇳x", 2), "a");
    assert_eq!(truncate_graphemes("a🇨🇳", 3), "a🇨🇳");
}

fn temp_dir(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "fullfold_quiet_unit_{}_{}",
        tag,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn tiff_bytes(width: u32, height: u32) -> Vec<u8> {
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        width,
        height,
        image::Rgba([200, 40, 40, 255]),
    ));
    let path = std::env::temp_dir().join(format!(
        "fullfold_tiff_src_{}_{}.tiff",
        std::process::id(),
        width * 1000 + height
    ));
    img.save_with_format(&path, image::ImageFormat::Tiff).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    bytes
}

#[test]
fn converts_tiff_to_png_and_keeps_svg_untouched() {
    let base = temp_dir("convert");
    let img_dir = base.join("图库 with space");
    std::fs::create_dir_all(&img_dir).unwrap();
    let tiff = img_dir.join("扫描 图.tiff");
    std::fs::write(&tiff, tiff_bytes(4, 3)).unwrap();
    let svg = img_dir.join("矢量 图.svg");
    std::fs::write(&svg, b"<svg/>").unwrap();

    let md = format!(
        "![t]({})\n\n![s]({})\n\n```md\n![]({})\n```\n",
        tiff.display(),
        svg.display(),
        tiff.display()
    );
    let (rewritten, guard) = stage_images_for_quiet(&md);
    let guard = guard.expect("TIFF 应被暂存");
    let lines: Vec<&str> = rewritten.lines().collect();
    // TIFF 转成无空格目录里的 PNG
    assert!(lines[0].starts_with("![t]("), "{rewritten}");
    assert!(lines[0].ends_with(".png)"), "{rewritten}");
    let staged = lines[0]
        .trim_start_matches("![t](")
        .trim_end_matches(')')
        .to_string();
    assert!(!staged.contains(' '), "{staged}");
    let staged_path = Path::new(&staged);
    assert!(staged_path.is_file(), "转存的 PNG 应真实存在：{staged}");
    assert_eq!(
        image::open(staged_path).unwrap().width(),
        4,
        "转存后应能解码"
    );
    // SVG 无法解码：保留原路径，不写会随 guard 删除的死临时路径
    assert_eq!(lines[2], format!("![s]({})", svg.display()));
    // 代码块里的图片语法不动
    assert_eq!(lines[5], format!("![]({})", tiff.display()));
    drop(guard);
    let _ = std::fs::remove_dir_all(&base);
}

/// 真实 Quiet 端到端：10 类网页内容一次性导入隔离库，再读 Quiet 自己生成的 XML 断言。
#[test]
fn end_to_end_rich_doc_export_with_local_quiet_cli_if_installed() {
    use fullfold_core::{
        Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
        Fullfold, Highlight, Patch,
    };

    let Some(bin) = find_quiet_bin() else {
        return;
    };
    let base = temp_dir("e2e");
    let lib_dir = base.join("lib");
    let sub_dir = lib_dir.join("inbox");
    let clip_lib = base.join("图库 with space");
    std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
    std::fs::create_dir_all(&sub_dir).unwrap();

    // 1x1 合法 PNG data URI
    let png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

    // 白名单外的 .tiff：放在含空格目录里，导出时必须转存成无空格 PNG
    let tiff_dir = base.join("扫描 目录");
    std::fs::create_dir_all(&tiff_dir).unwrap();
    let tiff = tiff_dir.join("图表 一.tiff");
    std::fs::write(&tiff, tiff_bytes(6, 4)).unwrap();

    let markdown = format!(
        concat!(
            "# 富文本标题\n\n",
            "## 公式\n\n",
            "中文公式$E=mc^2$紧邻汉字。\n\n",
            "$$\na=1\nb=2$$\n\n",
            "$$\n\\begin{{aligned}}x&=1\\\\\\alpha y&=2\\end{{aligned}}\n$$\n\n",
            "## 表格\n\n",
            "| 命令 | 说明 |\n| --- | --- |\n| `a | b` | 管道 |\n| `x ｜ y` | 全角 |\n\n",
            "## 代码\n\n",
            "    第一行 echo\n    第二行 log\n\n",
            "## HTML 残留\n\n",
            "<details><summary>更多</summary>细节 &amp; 其他 &nbsp; 文本 E=mc<sup>2</sup></details>\n\n",
            "-------\n\n",
            "自动链接 <https://example.com/a_(b)>\n\n",
            "引用式 [文字][ref]\n\n[ref]: https://example.com/target\n\n",
            "wiki 引用 [[不存在页面]] 结束\n\n",
            "![](https://cdn.example.com/a.png)\n\n",
            "![扫描]({})\n"
        ),
        tiff.display()
    );

    let backend = Fullfold::open(&clip_lib).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/a_(b)".into(),
            title: "富文本标题".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://cdn.example.com/a.png".into(),
            alt: "图A".into(),
            data_base64: Some(png_b64.into()),
            author: None,
            source_url: None,
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown,
            html: "<p>富文本标题</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let item_id = &report.items[0];
    backend
        .patch(
            item_id,
            &Patch {
                highlights: Some(vec![
                    Highlight {
                        id: "hl_2".into(),
                        start: 120,
                        end: 130,
                        quote: "[!NOTE] 第二段引文\n[[也不存在]]".into(),
                        color: "yellow".into(),
                        note: "批注第二行\n# 续行不是标题".into(),
                        created_at: 2,
                    },
                    Highlight {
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
    let exp = backend.export_quiet_markdown(item_id, true).unwrap();
    // 清洗后不应再有未被中和的 [[…]]
    assert!(
        !exp.markdown.contains("[[" ) || exp.markdown.contains("\\[[不存在页面]]"),
        "{}",
        exp.markdown
    );

    let doc_path = export_rich_doc_impl(
        &bin,
        Some(&lib_dir),
        &exp.title,
        &exp.markdown,
        "inbox",
        false,
    )
    .expect("quiet CLI 导入富文本文档应成功");
    assert!(doc_path.ends_with(".xml"), "unexpected path: {doc_path}");

    let xml_path = lib_dir.join(doc_path.replace('/', std::path::MAIN_SEPARATOR_STR));
    assert!(xml_path.is_file(), "应生成富文本 .xml：{}", xml_path.display());
    let xml = std::fs::read_to_string(&xml_path).unwrap();

    // 1) 结构：标题、标题块、段落
    assert!(xml.contains("<title>富文本标题</title>"), "{xml}");
    // 中和后原文仍可读，但不能再变成 wiki 链接/内部提及
    assert!(xml.contains("[[不存在页面]]"), "原文应保留可读：{xml}");
    assert!(!xml.contains("<cite"), "不应生成内部提及：{xml}");
    assert!(!xml.contains("not_found"), "{xml}");

    // 2) 图片全部落盘且非空
    let mut checked = 0usize;
    for part in xml.split("<img src=\"").skip(1) {
        if let Some(src) = part.split('"').next() {
            if src.starts_with(".assets/") {
                let in_lib = lib_dir.join(src);
                let in_sub = sub_dir.join(src);
                let file = if in_lib.is_file() {
                    in_lib
                } else {
                    assert!(
                        in_sub.is_file(),
                        "引用的资源文件未落盘：{src}（已查 {} 与 {}）",
                        in_lib.display(),
                        in_sub.display()
                    );
                    in_sub
                };
                assert!(
                    std::fs::metadata(&file).unwrap().len() > 0,
                    "资源文件为空：{}",
                    file.display()
                );
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 2, "PNG + 转存后的 TIFF 共 2 张图：{xml}");

    // 3) 公式：块级两行都在，矩阵换行保住，行内公式识别
    assert!(xml.contains("<latex>a=1\nb=2</latex>"), "块级公式末行被吞：{xml}");
    assert!(xml.contains("\\\\ \\alpha"), "矩阵换行被吃掉：{xml}");
    assert!(xml.contains("<latex>E=mc^2</latex>"), "行内公式未识别：{xml}");

    // 4) 表格列结构与内容
    let thead = xml.split("<thead>").nth(1).and_then(|s| s.split("</thead>").next()).unwrap();
    assert_eq!(thead.matches("<th>").count(), 2, "表格应为 2 列：{xml}");
    assert!(xml.contains("<code>a | b</code>"), "单元格代码内容被劈开：{xml}");
    assert!(xml.contains("<code>x | y</code>"), "全角竖线劈开列：{xml}");

    // 5) 代码块
    assert!(xml.contains("第一行 echo"), "{xml}");
    assert!(xml.contains("第二行 log"), "{xml}");
    assert!(!xml.contains("    echo"), "缩进代码块未转成围栏：{xml}");

    // 6) HTML 残留
    assert!(xml.contains("<b>更多</b>"), "{xml}");
    assert!(xml.contains("细节 &amp; 其他"), "{xml}");
    assert!(!xml.contains("&lt;details&gt;"), "{xml}");

    // 7) 高亮与批注（Markdown 文件导出仍保留文本汇总；Quiet 文档导出走 DocxXML）
    assert!(xml.contains("划词高亮与批注"), "{xml}");
    assert!(xml.contains("批注：批注第二行"), "{xml}");
    assert!(!xml.contains("<callout"), "高亮引文被误读成 Callout：{xml}");

    // 8) 链接：含 ) 的 URL 不被截断
    assert!(xml.contains("https://example.com/a_%28b%29"), "{xml}");
    assert!(xml.contains("https://example.com/target"), "{xml}");

    // 9) 重名二次导出拿到真实新路径
    let again = export_rich_doc_impl(
        &bin,
        Some(&lib_dir),
        &exp.title,
        &exp.markdown,
        "inbox",
        false,
    )
    .expect("重名导入也应成功");
    assert_ne!(again, doc_path, "重名导出应生成独立新文档");
    let again_path = lib_dir.join(again.replace('/', std::path::MAIN_SEPARATOR_STR));
    assert!(again_path.is_file(), "重名导出的文件应存在：{again}");
    assert_eq!(xml_files_count(&sub_dir), 2, "两次导出应有两篇独立文档");

    // Windows 上先释放图库句柄，否则临时目录删不掉。
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
    assert!(!base.exists(), "临时图库应被清掉：{}", base.display());
}

fn xml_files_count(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|ext| ext == "xml"))
                .count()
        })
        .unwrap_or(0)
}
/// 真实 quiet 0.2.3 / 0.2.5：DocxXML 原位 4 色 + 图片资产 + 旧版批注兜底。
#[test]
fn end_to_end_docxml_highlights_with_local_quiet_if_installed() {
    use fullfold_core::{
        Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
        Patch,
    };
    let Some(bin) = find_quiet_bin() else {
        return;
    };
    let base = temp_dir("docxml-hl");
    let lib_dir = base.join("lib");
    std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
    let md = "第一段有 黄色 与 绿色 高亮。\n\n第二段有 蓝色 和 粉色。\n\n![图](files/inline/pic.png)\n";
    let backend = Fullfold::open(&base.join("clip")).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource { url: "https://example.com/hl".into(), title: "原位高亮".into(), ..Default::default() },
        article: Some(CaptureArticle {
            markdown: md.into(),
            html: "<p>x</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = {
        let mut p = backend.original_path(&id).unwrap();
        while let Some(parent) = p.parent() {
            if parent.join("item.json").is_file() {
                break;
            }
            p = parent.to_path_buf();
        }
        p.parent().unwrap().to_path_buf()
    };
    std::fs::create_dir_all(item_dir.join("files/inline")).unwrap();
    std::fs::write(item_dir.join("files/inline/pic.png"), tiny_png()).unwrap();
    let mut hls = Vec::new();
    for (n, (quote, color, note)) in [
        ("黄色", "yellow", "黄批注"),
        ("绿色", "green", ""),
        ("蓝色", "blue", "蓝批注"),
        ("粉色", "pink", "粉批注"),
    ].iter().enumerate() {
        let start = md.find(quote).unwrap();
        hls.push(Highlight { id: format!("hl{n}"), start, end: start + quote.len(), quote: (*quote).into(), color: (*color).into(), note: (*note).into(), created_at: 1 });
    }
    backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
    let export = backend.export_quiet_docxml(&id, true).unwrap();
    assert!(export.unplaced.is_empty(), "{:?}", export.unplaced);
    let mut xml = export.xml.clone();
    std::fs::create_dir_all(lib_dir.join(".assets")).unwrap();
    for (n, asset) in export.assets.iter().enumerate() {
        let name = asset.file_name().unwrap().to_string_lossy().to_string();
        let unique = format!("test-{n}-{name}");
        std::fs::copy(asset, lib_dir.join(".assets").join(&unique)).unwrap();
        xml = xml.replace(&format!("src=\".assets/{name}\""), &format!("src=\".assets/{unique}\""));
        assert!(xml.contains(&unique), "{xml}");
    }
    let xml_path = base.join("doc.xml");
    std::fs::write(&xml_path, &xml).unwrap();
    let doc = import_docxml(&bin, Some(&lib_dir), &xml_path, "", false).unwrap();
    let xml_file = lib_dir.join(&doc);
    let imported = std::fs::read_to_string(&xml_file).unwrap();
    for color in ["light-yellow", "light-green", "light-blue", "light-red"] {
        assert!(imported.contains(&format!("background-color=\"{color}\"")), "{imported}");
    }
    assert!(imported.contains("<img src=\".assets/"), "{imported}");

    let blocks = list_blocks(&bin, &doc, Some(&lib_dir)).unwrap();
    let paragraph = blocks
        .iter()
        .find(|b| !b.is_quote_root && b.kind != "quote" && b.text.contains("黄色"))
        .expect("应有包含“黄色”的普通正文块");
    match add_comment(
        &bin,
        Some(&lib_dir),
        &doc,
        &paragraph.reference,
        "普通段落原位批注",
        "黄色",
        1,
        "Fullfold",
    ) {
        Ok(_rev) => {
            // 0.2.5+：引用块根带 --quote 会被 bad_args 拒绝，只能整块批注。
            let quote_root = blocks
                .iter()
                .find(|b| b.is_quote_root)
                .expect("元信息引用块根应存在");
            let err = add_comment(
                &bin,
                Some(&lib_dir),
                &doc,
                &quote_root.reference,
                "引用块根整块批注",
                "黄色",
                1,
                "Fullfold",
            )
            .unwrap_err();
            assert!(
                quote_block_rejects_inline_quote(&err),
                "引用块根带 --quote 应被识别为块级拒绝：{err}"
            );
            assert!(
                !comment_unsupported(&err),
                "bad_args 不得误判为旧版不支持 comment：{err}"
            );
            add_block_comment(
                &bin,
                Some(&lib_dir),
                &doc,
                &quote_root.reference,
                "引用块根不带 --quote 应整块落上",
                "Fullfold",
            )
            .expect("引用块根应支持不带 --quote 的整块批注");
        }
        Err(err) => {
            // 0.2.3 等旧版没有 comment 命令：保留原有的版本级降级断言。
            assert!(
                comment_unsupported(&err),
                "普通段落批注失败，但既非旧版不支持也非可识别错误：{err}"
            );
        }
    }

    insert_summary(&bin, Some(&lib_dir), &doc, None, "## 划词高亮与批注（未能原位标注）\n\n> 黄色\n\n批注：旧版也应优雅降级\n").unwrap();
    let blocks = list_blocks(&bin, &doc, Some(&lib_dir)).unwrap();
    assert!(blocks.iter().any(|b| b.text.contains("未能原位标注")), "{blocks:?}");

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}



