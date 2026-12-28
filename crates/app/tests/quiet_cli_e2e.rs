//! `quiet_cli` 解析、图片暂存与真实 Quiet CLI 端到端集成测试。

#![cfg(not(target_family = "wasm"))]

use std::path::{Path, PathBuf};

use fullfold_app::*;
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
    // 任意文件缺失报错（os error 2 / no such file）绝不能误判成未安装 CLI。
    assert_eq!(
        classify_error("Quiet 连接组件执行失败：/tmp/a.xml: No such file or directory (os error 2)"),
        QuietErrorKind::Other
    );
    assert_eq!(
        classify_error("未找到 Quiet 连接组件"),
        QuietErrorKind::NotInstalled
    );
}

#[test]
fn parses_new_rev_from_changes() {
    let out = "{\"changes\":[{\"path\":\"a.xml\",\"rev_before\":\"old\",\"rev\":\"new1\"}]}";
    assert_eq!(parse_new_rev(out), "new1");
    // 多行美化 JSON 与带前导日志行都必须能解析出 rev。
    let pretty = "{\n  \"changes\": [\n    {\n      \"path\": \"a.xml\",\n      \"rev\": \"rev-pretty-1\"\n    }\n  ]\n}\n";
    assert_eq!(parse_new_rev(pretty), "rev-pretty-1");
    let with_log = "debug line\n{\n  \"changes\": [\n    {\"rev\": \"rev-pretty-2\"}\n  ]\n}";
    assert_eq!(parse_new_rev(with_log), "rev-pretty-2");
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

    // 2) 图片全部落盘、引用落在目标库内且是可解码的有效附件。
    // Quiet 0.2.18 起把文档资源放到文档旁的 `<文档名>.assets/`，XML 写库内相对路径
    // `inbox/富文本标题.assets/...`；旧版写库根 `.assets/`（相对库根或文档目录）。
    // 兼容两种布局，但都要求解析到目标库内、互不重复、非空且能按原尺寸解码。
    let lib_canonical = std::fs::canonicalize(&lib_dir).expect("目标库应存在");
    let doc_dir = xml_path.parent().expect("文档应有父目录");
    let mut checked = 0usize;
    let mut attachments = std::collections::HashSet::new();
    let mut dimensions = std::collections::BTreeSet::new();
    for part in xml.split("<img src=\"").skip(1) {
        let src = part.split('"').next().expect("img src 应有闭合引号");
        assert!(!src.is_empty(), "img src 不能为空：{xml}");
        let src_path = Path::new(src);
        assert!(
            !src_path.is_absolute(),
            "Quiet 导出的图片引用应为目标库内相对路径：{src}"
        );
        let candidates = [lib_dir.join(src_path), doc_dir.join(src_path)];
        let file = candidates
            .iter()
            .find(|path| path.is_file())
            .unwrap_or_else(|| {
                panic!(
                    "引用的资源文件未落盘：{src}（已查 {} 与 {}）",
                    candidates[0].display(),
                    candidates[1].display()
                )
            });
        let file_canonical = std::fs::canonicalize(file).expect("资源文件应可规范化");
        assert!(
            file_canonical.starts_with(&lib_canonical),
            "图片引用不得越出目标库：{src} -> {}",
            file_canonical.display()
        );
        assert!(
            std::fs::metadata(&file_canonical).unwrap().len() > 0,
            "资源文件为空：{}",
            file_canonical.display()
        );
        assert!(
            attachments.insert(file_canonical.clone()),
            "图片引用重复指向同一附件：{src}"
        );
        let image = image::open(&file_canonical)
            .unwrap_or_else(|err| panic!("资源文件不是有效图片 {}：{err}", file_canonical.display()));
        dimensions.insert((image.width(), image.height()));
        checked += 1;
    }
    assert_eq!(checked, 2, "PNG + 转存后的 TIFF 共 2 张图：{xml}");
    assert_eq!(
        dimensions,
        [(1, 1), (6, 4)].into_iter().collect(),
        "两张附件应分别保持原 PNG 1x1 与 TIFF 6x4 转存后的有效尺寸"
    );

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
        hls.push(Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(),  id: format!("hl{n}"), start, end: start + quote.len(), quote: (*quote).into(), color: (*color).into(), note: (*note).into(), created_at: 1 });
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




/// 真实 `quiet 0.2.12` 双向同步端到端（隔离库，不触碰用户正式库）：
/// 导出 → Quiet 侧改正文 → 扫描识别待应用 → 更新到本文 → 增/改/删批注推回 Quiet。
#[test]
fn end_to_end_bidirectional_sync_with_local_quiet_if_installed() {
    use fullfold_app::bg::quiet_sync::{
        quiet_apply_remote_with_bin, quiet_import, quiet_push_notes_with_bin,
        quiet_sync_scan_collect_for_test,
    };
    use fullfold_app::bg::Msg;
    use fullfold_app::quiet_cli::{insert_summary, list_comments, read_markdown, restore_markdown};
    use fullfold_core::{
        Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
        Patch, QuietNoteOp, QuietPendingComment,
    };

    let Some(bin) = find_quiet_bin() else {
        return;
    };
    let base = temp_dir("bidir");
    let lib_dir = base.join("lib");
    std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
    std::fs::create_dir_all(lib_dir.join("inbox")).unwrap();
    std::fs::write(
        lib_dir.join(".quiet/format.json"),
        "{\n  \"format\": 6,\n  \"id\": \"11111111-2222-3333-4444-555555555555\"\n}\n",
    )
    .unwrap();

    let long_para = "长".repeat(45_000);
    let md = format!(
        "# 双向同步标题\n\n第一段 唯一锚点词 在这里。\n\n{long_para}\n\n结尾段落收束。\n"
    );
    let backend = Fullfold::open(&base.join("clip")).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/bidir".into(),
            title: "双向同步标题".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: md.clone(),
            html: "<p>x</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone();
    let start = md.find("唯一锚点词").unwrap();
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                    id: "hl_anchor".into(),
                    start,
                    end: start + "唯一锚点词".len(),
                    quote: "唯一锚点词".into(),
                    color: "yellow".into(),
                    note: "初始批注".into(),
                    created_at: 1,
                }]),
                ..Default::default()
            },
        )
        .unwrap();

    // 1) 导出到隔离库并自动关联；导出时已把初始批注推到 Quiet。
    let shared: fullfold_app::bg::SharedBackend = std::sync::Arc::new(backend);
    let msg = quiet_import(
        &shared,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        None,
        true,
        false,
        Some(&lib_dir),
        Some(&lib_dir),
        false,
        None,
        &mut |_, _, _| {},
    )
    .expect("真实导出应成功");
    assert!(msg.contains("已导出"), "{msg}");
    let doc = shared.item(&id).unwrap().quiet_doc.expect("导出后应自动关联");
    assert_eq!(doc.library_path, lib_dir.to_string_lossy());
    let rel = doc.path.clone();
    assert!(rel.ends_with(".xml"), "{rel}");

    // 2) read_markdown 必须显式 --max-chars 0：45k 字正文绝不截断到 40k。
    let full = read_markdown(&bin, Some(&lib_dir), &rel).expect("读取全文应成功");
    assert!(full.chars().count() > 45_000, "长文被截断：{}", full.chars().count());
    assert!(full.contains("结尾段落收束"), "长文尾段丢失");

    // 3) Quiet 侧改正文：扫描只能存快照并标记待应用，擅自覆盖正文绝对禁止。
    let rev_before = shared.item(&id).unwrap().quiet_doc.unwrap().last_rev;
    let rev_remote = insert_summary(
        &bin,
        Some(&lib_dir),
        &rel,
        None,
        "**Quiet 侧新增段落**：远端改动标记。\n",
    )
    .expect("Quiet 侧插入应成功");
    assert!(!rev_remote.is_empty());
    let msgs = quiet_sync_scan_collect_for_test(&shared, &bin);
    let mut saw_version = false;
    for msg in &msgs {
        if let Msg::QuietSyncItem {
            lost,
            version,
            error,
            item,
            ..
        } = msg
        {
            assert!(!lost, "文档存在时不能标记失联");
            assert!(error.is_none(), "{error:?}");
            if let Some(version) = version {
                saw_version = true;
                assert_eq!(version.rev, rev_remote);
            }
            let item = item.as_ref().expect("检测到新版本应回传条目");
            let doc = item.quiet_doc.as_ref().unwrap();
            assert_eq!(doc.last_rev, rev_before, "扫描不能动正文基线");
            assert_eq!(doc.pending_remote_rev, rev_remote);
        }
    }
    assert!(saw_version, "应保存 Quiet 新版本快照");
    let markdown_path = {
        let mut p = shared.original_path(&id).unwrap();
        while let Some(parent) = p.parent() {
            if parent.join("item.json").is_file() {
                p = parent.to_path_buf();
                break;
            }
            p = parent.to_path_buf();
        }
        p.join("files/content.md")
    };
    assert!(
        !std::fs::read_to_string(&markdown_path).unwrap().contains("远端改动标记"),
        "检测到新版本时不得擅自覆盖正文"
    );

    // 4) 更新到本文：写回 content.md、备份旧正文、刷新全文索引、清掉待应用标记。
    let applied = quiet_apply_remote_with_bin(&shared, &bin, &id).expect("更新到本文应成功");
    let doc = applied.item.quiet_doc.clone().expect("仍保持关联");
    assert_eq!(doc.last_rev, rev_remote);
    assert!(doc.pending_remote_rev.is_empty());
    let body = std::fs::read_to_string(&markdown_path).unwrap();
    assert!(body.contains("远端改动标记"), "{body}");
    let backup = shared.quiet_version_read(&id, &applied.backup.file).unwrap();
    assert!(backup.contains("唯一锚点词"), "旧正文应备份：{backup}");
    let hits = shared.search_groups("远端改动标记", None, 10).unwrap();
    assert!(
        !hits.body_hits.is_empty(),
        "更新到本文后全文索引必须立即可搜：{:?}",
        hits.body_total
    );

    // 5) 新增 / 修改 / 删除批注：全部走真实 comment 命令并记录线程 ID。
    let new_start = body.find("结尾段落").unwrap();
    let mut list = shared.item(&id).unwrap().highlights;
    list.push(Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
        id: "hl_new".into(),
        start: new_start,
        end: new_start + "结尾段落".len(),
        quote: "结尾段落".into(),
        color: "blue".into(),
        note: "后来补的批注".into(),
        created_at: 2,
    });
    shared
        .patch(&id, &Patch { highlights: Some(list), ..Default::default() })
        .unwrap();
    let add = QuietPendingComment {
        highlight_id: "hl_new".into(),
        quote: "结尾段落".into(),
        note: "后来补的批注".into(),
        created_at: 2,
        op: QuietNoteOp::Add,
        comment_id: String::new(),
    };
    let (_, pushed, pending, error) =
        quiet_push_notes_with_bin(&shared, &bin, &id, vec![add]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let doc = shared.item(&id).unwrap().quiet_doc.unwrap();
    let link = doc.comment_ids.get("hl_new").expect("应记录真实批注线程");
    assert!(!link.comment_id.is_empty() && !link.reply_id.is_empty());
    let comments = list_comments(&bin, Some(&lib_dir), &rel).unwrap();
    assert!(
        comments.iter().any(|c| c.id == link.comment_id
            && c.replies.iter().any(|r| r.text.contains("后来补的批注"))),
        "Quiet 应出现新增批注：{comments:?}"
    );

    let mut list = shared.item(&id).unwrap().highlights;
    list.iter_mut()
        .find(|hl| hl.id == "hl_new")
        .unwrap()
        .note = "改过的新批注".into();
    shared
        .patch(&id, &Patch { highlights: Some(list), ..Default::default() })
        .unwrap();
    let update = QuietPendingComment {
        highlight_id: "hl_new".into(),
        quote: "结尾段落".into(),
        note: "改过的新批注".into(),
        created_at: 2,
        op: QuietNoteOp::Update,
        comment_id: link.comment_id.clone(),
    };
    let (_, pushed, pending, error) =
        quiet_push_notes_with_bin(&shared, &bin, &id, vec![update]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let comments = list_comments(&bin, Some(&lib_dir), &rel).unwrap();
    assert!(
        comments.iter().any(|c| c.id == link.comment_id
            && c.replies.iter().any(|r| r.text.contains("改过的新批注"))),
        "Quiet 里批注文字应被修改：{comments:?}"
    );

    let mut list = shared.item(&id).unwrap().highlights;
    list.retain(|hl| hl.id != "hl_new");
    shared
        .patch(&id, &Patch { highlights: Some(list), ..Default::default() })
        .unwrap();
    let delete = QuietPendingComment {
        highlight_id: "hl_new".into(),
        quote: "结尾段落".into(),
        note: String::new(),
        created_at: 2,
        op: QuietNoteOp::Delete,
        comment_id: link.comment_id.clone(),
    };
    let (_, pushed, pending, error) =
        quiet_push_notes_with_bin(&shared, &bin, &id, vec![delete]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let comments = list_comments(&bin, Some(&lib_dir), &rel).unwrap();
    assert!(
        !comments.iter().any(|c| c.id == link.comment_id),
        "Quiet 里批注线程应被删除：{comments:?}"
    );

    // 6) restore_markdown：按稳定 b.id 删块，整篇替换为一个事务。
    let rev_restore = restore_markdown(
        &bin,
        Some(&lib_dir),
        &rel,
        "# 恢复后的正文\n\n稳定删块验证。\n",
    )
    .expect("按 b.id 整篇恢复应成功");
    assert!(!rev_restore.is_empty());
    let restored = read_markdown(&bin, Some(&lib_dir), &rel).unwrap();
    assert!(restored.contains("恢复后的正文"), "{restored}");
    assert!(!restored.contains("结尾段落收束"), "旧块应被整篇替换：{restored}");

    drop(shared);
    let _ = std::fs::remove_dir_all(&base);
    assert!(!base.exists(), "临时隔离库应被清理");
}

/// 探针式 mock CLI：记录参数与 stdin，用来钉住 `--max-chars 0` 和按 `b.id` 删块的脚本。
#[cfg(not(target_family = "wasm"))]
fn write_quiet_probe_mock(base: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let args_log = base.join("probe-args.log");
    let stdin_log = base.join("probe-stdin.log");
    let py = base.join("probe_quiet.py");
    let script = format!(
        r#"import sys, pathlib
# 英文 Windows 管道默认 cp1252；显式 UTF-8 + LF，和真实 quiet CLI 的输出保持一致。
sys.stdout.reconfigure(encoding='utf-8', newline='\n')
sys.stderr.reconfigure(encoding='utf-8', newline='\n')
state = pathlib.Path(r'{base}')
args = sys.argv[1:]
with open(r'{args_log}', 'a', encoding='utf-8') as f:
    f.write('\t'.join(args) + '\n')
rest = args
if '--library' in args:
    i = args.index('--library'); rest = args[:i] + args[i+2:]
cmd = rest[0] if rest else ''
if cmd == 'info':
    print('{{"rev":"rev-probe"}}')
elif cmd == 'run':
    pathlib.Path(r'{stdin_log}').write_bytes(sys.stdin.buffer.read())
    print('{{"ok":true}}')
else:
    print('# ok')
"#,
        base = base.display().to_string().replace('\\', "\\\\"),
        args_log = args_log.display().to_string().replace('\\', "\\\\"),
        stdin_log = stdin_log.display().to_string().replace('\\', "\\\\"),
    );
    std::fs::write(&py, script).unwrap();
    #[cfg(windows)]
    let bin = {
        let path = base.join("probe-quiet.cmd");
        std::fs::write(&path, format!("@echo off\r\npython -X utf8 \"{}\" %*\r\n", py.display())).unwrap();
        path
    };
    #[cfg(unix)]
    let bin = {
        use std::os::unix::fs::PermissionsExt;
        let path = base.join("probe-quiet.sh");
        std::fs::write(&path, format!("#!/bin/sh\nexec python3 \"{}\" \"$@\"\n", py.display())).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    };
    (bin, args_log, stdin_log)
}

#[test]
#[cfg(not(target_family = "wasm"))]
fn read_markdown_requests_full_content_and_scoped_library() {
    let base = temp_dir("maxchars");
    let (bin, args_log, _) = write_quiet_probe_mock(&base);
    let out = read_markdown(&bin, Some(Path::new("/tmp/fullfold-lib")), "inbox/a.xml").unwrap();
    assert_eq!(out, "# ok");
    let args = std::fs::read_to_string(&args_log).unwrap();
    assert!(args.contains("--max-chars\t0"), "必须显式 --max-chars 0：{args}");
    assert!(args.contains("--library\t/tmp/fullfold-lib"), "有库根必须带 --library：{args}");
    assert!(args.contains("inbox/a.xml"), "{args}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
#[cfg(not(target_family = "wasm"))]
fn restore_markdown_removes_blocks_by_stable_id() {
    let base = temp_dir("restore-id");
    let (bin, args_log, stdin_log) = write_quiet_probe_mock(&base);
    let rev = restore_markdown(&bin, Some(Path::new("/tmp/fullfold-lib")), "inbox/a.xml", "# 新正文\n")
        .expect("探针 mock 应成功");
    assert_eq!(rev, "rev-probe");
    let script = std::fs::read_to_string(&stdin_log).unwrap();
    assert!(script.contains("b.id"), "删块必须用稳定 b.id：{script}");
    assert!(!script.contains("b.ref"), "不能用会漂移的 b.ref：{script}");
    let args = std::fs::read_to_string(&args_log).unwrap();
    assert!(args.contains("--library\t/tmp/fullfold-lib"), "{args}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn parses_comment_thread_and_reply_ids_from_json() {
    // 真 CLI（0.2.12）新增批注的 JSON：线程 ID 与首条回复 ID 分别在 added.id / replies[0].id。
    let added = concat!(
        "{\"path\":\"a.xml\",\"added\":{\"id\":\"c0r4\",\"status\":\"open\",",
        "\"replies\":[{\"id\":\"racmi\",\"text\":\"批注\"}]},",
        "\"changes\":[{\"path\":\"a.xml\",\"rev\":\"rev-new\"}],\"committed\":true}\n"
    );
    let parsed = parse_comment_added(added);
    assert_eq!(parsed.rev, "rev-new");
    assert_eq!(parsed.comment_id, "c0r4");
    assert_eq!(parsed.reply_id, "racmi");
    // 编辑回包把线程放在 comment 字段里。
    let edited = "{\"comment\":{\"id\":\"c0r4\",\"replies\":[{\"id\":\"racmi\",\"text\":\"改后\"}]},\"changes\":[{\"rev\":\"rev-edit\"}]}";
    let parsed = parse_comment_added(edited);
    assert_eq!(parsed.rev, "rev-edit");
    assert_eq!(parsed.comment_id, "c0r4");
    assert_eq!(parsed.reply_id, "racmi");
    assert_eq!(parse_comment_added("not json").comment_id, "");
}

#[test]
#[cfg(not(target_family = "wasm"))]
fn real_quiet_cli_handles_leading_dash_args_and_two_same_name_libraries() {
    use fullfold_app::bg::quiet_sync::{quiet_import, quiet_push_notes_with_bin};
    use fullfold_core::{
        CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight, Patch,
        QuietNoteOp, QuietPendingComment,
    };

    let Some(bin) = find_quiet_bin() else {
        return;
    };
    let base = temp_dir("dash-dup-libs");
    // 两个同名 Quiet 仓库（都叫 notes），分别在不同父目录。
    let lib_a = base.join("work/notes");
    let lib_b = base.join("personal/notes");
    for (dir, id_str) in [
        (&lib_a, "aaaaaaaa-1111-2222-3333-444444444444"),
        (&lib_b, "bbbbbbbb-1111-2222-3333-444444444444"),
    ] {
        std::fs::create_dir_all(dir.join(".quiet")).unwrap();
        std::fs::write(
            dir.join(".quiet/format.json"),
            format!("{{\n  \"format\": 6,\n  \"id\": \"{id_str}\"\n}}\n"),
        )
        .unwrap();
    }
    std::fs::create_dir_all(lib_a.join("only-in-a")).unwrap();
    std::fs::create_dir_all(lib_b.join("only-in-b")).unwrap();

    // 1) 同名库列表隔离：list_folders_in 传 lib_b 只看到 only-in-b，绝不串到 lib_a。
    let folders_b = list_folders_in(&bin, "notes", Some(&lib_b)).expect("列出 lib_b 文件夹应成功");
    assert!(folders_b.iter().any(|f| f.path == "notes/only-in-b"), "{folders_b:?}");
    assert!(!folders_b.iter().any(|f| f.path.contains("only-in-a")), "{folders_b:?}");

    // 2) 前导 `-` 子目录名与文档标题：在 lib_b 下创建 `- 子目录` 与 `- 标题` 文档。
    let created_dir = create_folder_in(&bin, Some(&lib_b), "only-in-b", "- 子目录")
        .expect("前导 - 子目录创建应成功");
    assert!(created_dir.ends_with("- 子目录"), "{created_dir}");
    let created_doc = export_rich_doc_impl(
        &bin,
        Some(&lib_b),
        "- 前导短横标题",
        "正文含 - 重要观点 与 --flag-quote 词句。\n",
        &created_dir,
        false,
    )
    .expect("前导 - 文档标题导出应成功");
    assert!(created_doc.contains("- 前导短横标题"), "{created_doc}");

    // 3) 真 CLI 批注前导 `-` / `--`：新增、修改、删除全部成功。
    let blocks = list_blocks(&bin, &created_doc, Some(&lib_b)).expect("读块应成功");
    let block_ref = &blocks[0].reference;
    let added1 = add_comment(
        &bin,
        Some(&lib_b),
        &created_doc,
        block_ref,
        "- 重要观点",
        "- 重要观点",
        1,
        "Fullfold",
    )
    .expect("前导 `- 重要观点` 批注不得报 unknown option");
    assert!(!added1.comment_id.is_empty());
    let added2 = add_comment(
        &bin,
        Some(&lib_b),
        &created_doc,
        block_ref,
        "--page",
        "--flag-quote",
        1,
        "Fullfold",
    )
    .expect("前导 `--page` 批注与 `--flag-quote` 引文不得被误判为选项");
    assert!(!added2.comment_id.is_empty());
    let edit_rev = edit_comment(
        &bin,
        Some(&lib_b),
        &created_doc,
        &added1.comment_id,
        &added1.reply_id,
        "--edited-note",
    )
    .expect("前导 `--edited-note` 修改批注应成功");
    assert!(!edit_rev.is_empty());
    let comments = list_comments(&bin, Some(&lib_b), &created_doc).unwrap();
    assert!(comments.iter().any(|c| c.id == added1.comment_id
        && c.replies.iter().any(|r| r.text.contains("edited-note"))));
    delete_comment(&bin, Some(&lib_b), &created_doc, &added2.comment_id)
        .expect("删除批注应成功");

    // 4) 同名库导出 + 实时推批注只落到选中的 lib_b，lib_a 保持零文件。
    let backend: fullfold_app::bg::SharedBackend =
        std::sync::Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "第一段 精准落库词 校验。\n";
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/same-name-lib".into(),
            title: "同名库导出验证".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: md.into(),
            html: "<p>x</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone();
    quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "only-in-b",
        None,
        false,
        false,
        Some(&lib_b),
        Some(&lib_b),
        false,
        None,
        &mut |_, _, _| {},
    )
    .expect("导出到第二个同名库 lib_b 应成功");
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert_eq!(doc.library_path, lib_b.to_string_lossy());
    assert!(
        std::fs::read_dir(lib_a.join("only-in-a")).unwrap().count() == 0,
        "另一个同名库 lib_a 不得被写入"
    );
    let pos = md.find("精准落库词").unwrap();
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                    id: "hl_dash".into(),
                    start: pos,
                    end: pos + "精准落库词".len(),
                    quote: "精准落库词".into(),
                    color: "yellow".into(),
                    note: "- 重要观点".into(),
                    created_at: 1,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    let (_, pushed, pending, err) = quiet_push_notes_with_bin(
        &backend,
        &bin,
        &id,
        vec![QuietPendingComment {
            highlight_id: "hl_dash".into(),
            quote: "精准落库词".into(),
            note: "- 重要观点".into(),
            created_at: 1,
            op: QuietNoteOp::Add,
            comment_id: String::new(),
        }],
    );
    assert!(err.is_none(), "{err:?}");
    assert_eq!((pushed, pending), (1, 0));

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
#[cfg(not(target_family = "wasm"))]
fn real_quiet_cli_restore_version_converges_both_sides_end_to_end() {
    use fullfold_app::bg::quiet_sync::{
        quiet_apply_remote_with_bin, quiet_import, quiet_restore_version_with_bin,
        quiet_sync_scan_collect_for_test,
    };
    use fullfold_app::bg::Msg;
    use fullfold_core::{CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold};

    let Some(bin) = find_quiet_bin() else {
        return;
    };
    let base = temp_dir("restore-e2e");
    let lib_dir = base.join("lib");
    std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
    std::fs::create_dir_all(lib_dir.join("inbox")).unwrap();
    std::fs::write(
        lib_dir.join(".quiet/format.json"),
        "{\n  \"format\": 6,\n  \"id\": \"cccccccc-1111-2222-3333-444444444444\"\n}\n",
    )
    .unwrap();

    let backend: fullfold_app::bg::SharedBackend =
        std::sync::Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/restore-e2e".into(),
            title: "版本恢复双端闭环".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "初始正文 零号版本。\n".into(),
            html: "<p>初始</p>".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone();
    quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        None,
        false,
        false,
        Some(&lib_dir),
        Some(&lib_dir),
        false,
        None,
        &mut |_, _, _| {},
    )
    .expect("导出应成功");
    let rel = backend.item(&id).unwrap().quiet_doc.unwrap().path;

    // 1) Quiet 侧写入版本一 → 扫描存档 v1 → 更新到本文。
    insert_summary(&bin, Some(&lib_dir), &rel, None, "版本一专属内容。\n").unwrap();
    let msgs1 = quiet_sync_scan_collect_for_test(&backend, &bin);
    let v1_file = msgs1
        .iter()
        .find_map(|m| match m {
            Msg::QuietSyncItem {
                version: Some(v), ..
            } => Some(v.file.clone()),
            _ => None,
        })
        .expect("应存下版本一快照");
    quiet_apply_remote_with_bin(&backend, &bin, &id).unwrap();

    // 2) Quiet 侧再写入版本二 → 扫描存档 v2 → 更新到本文。
    insert_summary(&bin, Some(&lib_dir), &rel, None, "版本二后来追加内容。\n").unwrap();
    let _ = quiet_sync_scan_collect_for_test(&backend, &bin);
    quiet_apply_remote_with_bin(&backend, &bin, &id).unwrap();

    // 3) 用版本一快照恢复：Quiet 与 Fullfold 本地 content.md 必须双端一致回到版本一！
    let outcome = quiet_restore_version_with_bin(&backend, &bin, &id, &v1_file)
        .expect("真 CLI 版本恢复应成功");
    let doc = outcome.item.quiet_doc.expect("应保持关联");
    let quiet_info = info(&bin, Some(&lib_dir), &rel).unwrap();
    assert_eq!(doc.last_rev, quiet_info.rev, "本地 last_rev 必须等于 Quiet 最新 rev");
    assert!(doc.pending_remote_rev.is_empty(), "恢复后待应用标记必须清空");

    let quiet_md = read_markdown(&bin, Some(&lib_dir), &rel).unwrap();
    let local_md_path = {
        let mut p = backend.original_path(&id).unwrap();
        while let Some(parent) = p.parent() {
            if parent.join("item.json").is_file() {
                p = parent.to_path_buf();
                break;
            }
            p = parent.to_path_buf();
        }
        p.join("files/content.md")
    };
    let local_md = std::fs::read_to_string(&local_md_path).unwrap();
    assert!(quiet_md.contains("版本一专属内容"), "Quiet 应回到版本一：{quiet_md}");
    assert!(!quiet_md.contains("版本二后来追加内容"), "Quiet 不应残留版本二：{quiet_md}");
    assert!(local_md.contains("版本一专属内容"), "Fullfold 本地正文应回到版本一：{local_md}");
    assert!(!local_md.contains("版本二后来追加内容"), "Fullfold 本地正文不应残留版本二：{local_md}");

    // 恢复前的本地版本二内容必须已备份。
    let backup = backend.quiet_version_read(&id, &outcome.backup.file).unwrap();
    assert!(backup.contains("版本二后来追加内容"), "恢复前旧正文应留备份：{backup}");

    // FTS 检索与当前恢复后的正文一致。
    let hits_v1 = backend.search_groups("版本一专属内容", None, 10).unwrap();
    assert!(hits_v1.body_hits.iter().any(|h| h.id == id));
    let hits_v2 = backend.search_groups("版本二后来追加内容", None, 10).unwrap();
    assert!(!hits_v2.body_hits.iter().any(|h| h.id == id));

    // 4) 再次扫描：双端完全一致，不得产生新快照或待应用提示！
    let msgs_after = quiet_sync_scan_collect_for_test(&backend, &bin);
    for msg in &msgs_after {
        if let Msg::QuietSyncItem {
            lost,
            version,
            remote_pending,
            error,
            ..
        } = msg
        {
            assert!(!lost);
            assert!(error.is_none(), "{error:?}");
            assert!(version.is_none(), "双端一致后不得再存快照");
            assert!(!remote_pending, "双端一致后不得再提示远端改动");
        }
    }

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}
